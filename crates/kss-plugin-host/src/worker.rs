//! 隔離ワーカープロセスとの RPC、およびワーカーバイナリの stdio ループ。
//!
//! 1 プラグインインスタンス = 1 子プロセス。プラグインが segfault/abort しても
//! ホストは巻き込まれず、切断を検出して直前の保存状態から再起動できる。

use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use crate::error::{PluginError, Result};
use crate::mock::MockPlugin;
use crate::protocol::{
    CMD_CLOSE_EDITOR, CMD_GET_PARAM_STRING, CMD_LIST_BUSES, CMD_LIST_PARAMS, CMD_LIST_PROGRAMS,
    CMD_LOAD, CMD_LOAD_STATE, CMD_OPEN_EDITOR, CMD_PROCESS, CMD_SAVE_STATE, CMD_SELECT_PROGRAM,
    CMD_SET_BYPASS, CMD_SET_PARAM, CMD_SHUTDOWN, CMD_SIMULATE_CRASH, Cursor, decode_events,
    encode_events, put_bytes, put_f64, put_str, put_u16, put_u32, read_request, read_response,
    write_request, write_response,
};
use crate::types::{
    PluginBusInfo, PluginBusLayout, PluginDescriptor, PluginEvent, PluginFormat,
    PluginParameterInfo, PluginProgram, PluginProgramList, PluginProgramsInfo, PluginUnitInfo,
};

/// ワーカー RPC の失敗区分。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RpcError {
    /// プロセス切断・EOF・ブロークンパイプ（クラッシュを含む）。
    Closed(String),
    /// プロトコル違反。
    Protocol(String),
}

impl RpcError {
    pub(crate) fn into_plugin_error(self, plugin: crate::types::PluginId) -> PluginError {
        match self {
            RpcError::Closed(detail) => PluginError::WorkerCrashed { plugin, detail },
            RpcError::Protocol(m) => PluginError::WorkerProtocol(m),
        }
    }
}

/// 隔離ワーカーの実行モード。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerMode {
    /// 指定したワーカー実行ファイルを子プロセスとして起動する（本番経路）。
    Process(PathBuf),
    /// 同一プロセス内の参照モック（CI・単体テストのフォールバック）。
    InProcess,
}

impl WorkerMode {
    /// プロセス隔離されているか。
    pub fn is_process_isolated(&self) -> bool {
        matches!(self, WorkerMode::Process(_))
    }
}

pub(crate) struct ProcessWorker {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl ProcessWorker {
    fn spawn(path: &Path) -> Result<Self> {
        let mut child = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| PluginError::WorkerLaunch {
                path: path.to_path_buf(),
                message: e.to_string(),
            })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| PluginError::WorkerLaunch {
                path: path.to_path_buf(),
                message: "worker stdin unavailable".into(),
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| PluginError::WorkerLaunch {
                path: path.to_path_buf(),
                message: "worker stdout unavailable".into(),
            })?;
        Ok(Self {
            child,
            stdin: BufWriter::new(stdin),
            stdout: BufReader::new(stdout),
        })
    }

    fn rpc(&mut self, kind: u32, payload: &[u8]) -> std::result::Result<Vec<u8>, RpcError> {
        if let Err(e) = write_request(&mut self.stdin, kind, payload) {
            return Err(RpcError::Closed(format!("write failed: {e}")));
        }
        let (status, body) = match read_response(&mut self.stdout) {
            Ok(v) => v,
            Err(e) => return Err(RpcError::Closed(format!("read failed: {e}"))),
        };
        if status == 0 {
            Ok(body)
        } else {
            let msg = String::from_utf8_lossy(&body).into_owned();
            Err(RpcError::Protocol(format!("worker error: {msg}")))
        }
    }

    fn wait_dead(&mut self) -> String {
        match self.child.wait() {
            Ok(status) => format!("worker exited with {status}"),
            Err(e) => format!("worker wait failed: {e}"),
        }
    }
}

impl Drop for ProcessWorker {
    fn drop(&mut self) {
        // 正常終了を試み、残っていれば確実に終了させてゾンビを残さない。
        let _ = write_request(&mut self.stdin, CMD_SHUTDOWN, &[]);
        match self.child.try_wait() {
            Ok(Some(_)) => {}
            _ => {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }
}

/// ワーカーへのハンドル（プロセス隔離 or 参照モック）。
pub(crate) enum WorkerHandle {
    Process(ProcessWorker),
    InProcess(Option<MockPlugin>),
}

impl WorkerHandle {
    pub(crate) fn load(
        mode: &WorkerMode,
        descriptor: &PluginDescriptor,
        initial_state: Option<&[u8]>,
    ) -> Result<(Self, u32)> {
        let mut payload = Vec::new();
        payload.push(descriptor.format.code());
        put_u32(&mut payload, descriptor.latency_samples);
        put_str(&mut payload, &descriptor.id);
        put_bytes(&mut payload, initial_state.unwrap_or(&[]));
        match mode {
            WorkerMode::Process(path) => {
                let mut worker = ProcessWorker::spawn(path)?;
                let body = worker
                    .rpc(CMD_LOAD, &payload)
                    .map_err(|e| e.into_plugin_error(crate::types::PluginId(0)))?;
                let mut cursor = Cursor::new(&body);
                let latency = cursor
                    .u32()
                    .map_err(|e| PluginError::WorkerProtocol(e.to_string()))?;
                Ok((WorkerHandle::Process(worker), latency))
            }
            WorkerMode::InProcess => {
                let plugin = MockPlugin::new(descriptor, initial_state)?;
                let latency = plugin.latency_samples();
                Ok((WorkerHandle::InProcess(Some(plugin)), latency))
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        samples: &mut [f32],
        channels: u16,
        sample_rate: u32,
        events: &[PluginEvent],
    ) -> std::result::Result<(), RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let mut payload = Vec::new();
                put_u32(&mut payload, sample_rate);
                put_u16(&mut payload, channels);
                put_u32(
                    &mut payload,
                    (samples.len() / channels.max(1) as usize) as u32,
                );
                encode_events(&mut payload, events);
                for s in samples.iter() {
                    payload.extend_from_slice(&s.to_le_bytes());
                }
                let body = worker.rpc(CMD_PROCESS, &payload)?;
                if body.len() != samples.len() * 4 {
                    return Err(RpcError::Protocol(format!(
                        "process response length {} does not match {} samples",
                        body.len(),
                        samples.len()
                    )));
                }
                for (dst, chunk) in samples.iter_mut().zip(body.as_chunks::<4>().0) {
                    *dst = f32::from_le_bytes(*chunk);
                }
                Ok(())
            }
            WorkerHandle::InProcess(plugin) => {
                let Some(plugin) = plugin.as_mut() else {
                    return Err(RpcError::Closed("in-process plugin is dead".into()));
                };
                plugin
                    .process(samples, channels, sample_rate, events)
                    .map_err(|e| RpcError::Protocol(e.to_string()))
            }
        }
    }

    pub(crate) fn save_state(&mut self) -> std::result::Result<Vec<u8>, RpcError> {
        match self {
            WorkerHandle::Process(worker) => worker.rpc(CMD_SAVE_STATE, &[]),
            WorkerHandle::InProcess(plugin) => match plugin {
                Some(p) => Ok(p.save_state()),
                None => Err(RpcError::Closed("in-process plugin is dead".into())),
            },
        }
    }

    pub(crate) fn load_state(&mut self, state: &[u8]) -> std::result::Result<(), RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let mut payload = Vec::new();
                put_bytes(&mut payload, state);
                worker.rpc(CMD_LOAD_STATE, &payload).map(|_| ())
            }
            WorkerHandle::InProcess(plugin) => match plugin {
                Some(p) => p
                    .load_state(state)
                    .map_err(|e| RpcError::Protocol(e.to_string())),
                None => Err(RpcError::Closed("in-process plugin is dead".into())),
            },
        }
    }

    pub(crate) fn set_parameter(
        &mut self,
        key: &str,
        value: f64,
    ) -> std::result::Result<(), RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let mut payload = Vec::new();
                put_str(&mut payload, key);
                put_f64(&mut payload, value);
                worker.rpc(CMD_SET_PARAM, &payload).map(|_| ())
            }
            WorkerHandle::InProcess(plugin) => match plugin {
                Some(p) => p
                    .set_parameter(key, value)
                    .map_err(|e| RpcError::Protocol(e.to_string())),
                None => Err(RpcError::Closed("in-process plugin is dead".into())),
            },
        }
    }

    fn introspection_unsupported<T>() -> std::result::Result<T, RpcError> {
        Err(RpcError::Protocol(
            "worker error: VST3 plugin introspection is only supported by the VST3 worker".into(),
        ))
    }

    pub(crate) fn list_parameters(
        &mut self,
    ) -> std::result::Result<Vec<PluginParameterInfo>, RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let body = worker.rpc(CMD_LIST_PARAMS, &[])?;
                decode_parameters(&body)
            }
            WorkerHandle::InProcess(_) => Self::introspection_unsupported(),
        }
    }

    pub(crate) fn get_parameter_string(
        &mut self,
        param_id: u32,
    ) -> std::result::Result<String, RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let mut payload = Vec::new();
                put_u32(&mut payload, param_id);
                let body = worker.rpc(CMD_GET_PARAM_STRING, &payload)?;
                let mut cursor = Cursor::new(&body);
                let text = cursor.string().map_err(protocol_err)?;
                Ok(text)
            }
            WorkerHandle::InProcess(_) => Self::introspection_unsupported(),
        }
    }

    pub(crate) fn list_programs(&mut self) -> std::result::Result<PluginProgramsInfo, RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let body = worker.rpc(CMD_LIST_PROGRAMS, &[])?;
                decode_programs(&body)
            }
            WorkerHandle::InProcess(_) => Self::introspection_unsupported(),
        }
    }

    pub(crate) fn select_program(
        &mut self,
        list_id: i32,
        program_index: i32,
    ) -> std::result::Result<(), RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let mut payload = Vec::new();
                put_u32(&mut payload, list_id as u32);
                put_u32(&mut payload, program_index as u32);
                worker.rpc(CMD_SELECT_PROGRAM, &payload).map(|_| ())
            }
            WorkerHandle::InProcess(_) => Self::introspection_unsupported(),
        }
    }

    pub(crate) fn set_bypass(&mut self, bypass: bool) -> std::result::Result<(), RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let payload = [u8::from(bypass)];
                worker.rpc(CMD_SET_BYPASS, &payload).map(|_| ())
            }
            WorkerHandle::InProcess(_) => Self::introspection_unsupported(),
        }
    }

    pub(crate) fn list_buses(&mut self) -> std::result::Result<PluginBusLayout, RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let body = worker.rpc(CMD_LIST_BUSES, &[])?;
                decode_buses(&body)
            }
            WorkerHandle::InProcess(_) => Self::introspection_unsupported(),
        }
    }

    fn editor_unsupported<T>() -> std::result::Result<T, RpcError> {
        Err(RpcError::Protocol(
            "worker error: VST3 editor is only supported by the VST3 worker".into(),
        ))
    }

    pub(crate) fn open_editor(&mut self) -> std::result::Result<u64, RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                let body = worker.rpc(CMD_OPEN_EDITOR, &[])?;
                let mut cursor = Cursor::new(&body);
                let window_id = cursor.u64().map_err(protocol_err)?;
                Ok(window_id)
            }
            WorkerHandle::InProcess(_) => Self::editor_unsupported(),
        }
    }

    pub(crate) fn close_editor(&mut self) -> std::result::Result<(), RpcError> {
        match self {
            WorkerHandle::Process(worker) => worker.rpc(CMD_CLOSE_EDITOR, &[]).map(|_| ()),
            WorkerHandle::InProcess(_) => Self::editor_unsupported(),
        }
    }

    pub(crate) fn simulate_crash(&mut self) -> std::result::Result<(), RpcError> {
        match self {
            WorkerHandle::Process(worker) => {
                // クラッシュコマンド送信後の EOF を正常な「クラッシュ確認」として扱う。
                let _ = write_request(&mut worker.stdin, CMD_SIMULATE_CRASH, &[]);
                match read_response(&mut worker.stdout) {
                    Ok(_) => Err(RpcError::Protocol(
                        "worker unexpectedly survived crash request".into(),
                    )),
                    Err(_) => {
                        let _ = worker.wait_dead();
                        Ok(())
                    }
                }
            }
            WorkerHandle::InProcess(plugin) => {
                *plugin = None;
                Ok(())
            }
        }
    }
}

fn protocol_err(error: std::io::Error) -> RpcError {
    RpcError::Protocol(format!("malformed worker response: {error}"))
}

fn decode_parameters(body: &[u8]) -> std::result::Result<Vec<PluginParameterInfo>, RpcError> {
    let mut cursor = Cursor::new(body);
    let count = cursor.u32().map_err(protocol_err)? as usize;
    if count > 1_000_000 {
        return Err(RpcError::Protocol(format!(
            "malformed worker response: too many parameters ({count})"
        )));
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let id = cursor.u32().map_err(protocol_err)?;
        let title = cursor.string().map_err(protocol_err)?;
        let short_title = cursor.string().map_err(protocol_err)?;
        let units = cursor.string().map_err(protocol_err)?;
        let step_count = cursor.i32().map_err(protocol_err)?;
        let default_normalized = cursor.f64().map_err(protocol_err)?;
        let current_normalized = cursor.f64().map_err(protocol_err)?;
        let flags = cursor.u32().map_err(protocol_err)?;
        out.push(PluginParameterInfo {
            id,
            title,
            short_title,
            units,
            step_count,
            default_normalized,
            current_normalized,
            flags,
        });
    }
    Ok(out)
}

fn decode_programs(body: &[u8]) -> std::result::Result<PluginProgramsInfo, RpcError> {
    let mut cursor = Cursor::new(body);
    let unit_count = cursor.u32().map_err(protocol_err)? as usize;
    if unit_count > 100_000 {
        return Err(RpcError::Protocol(format!(
            "malformed worker response: too many units ({unit_count})"
        )));
    }
    let mut units = Vec::with_capacity(unit_count);
    for _ in 0..unit_count {
        let id = cursor.i32().map_err(protocol_err)?;
        let parent_id = cursor.i32().map_err(protocol_err)?;
        let name = cursor.string().map_err(protocol_err)?;
        let program_list_id = cursor.i32().map_err(protocol_err)?;
        units.push(PluginUnitInfo {
            id,
            parent_id,
            name,
            program_list_id,
        });
    }
    let list_count = cursor.u32().map_err(protocol_err)? as usize;
    if list_count > 100_000 {
        return Err(RpcError::Protocol(format!(
            "malformed worker response: too many program lists ({list_count})"
        )));
    }
    let mut lists = Vec::with_capacity(list_count);
    for _ in 0..list_count {
        let id = cursor.i32().map_err(protocol_err)?;
        let name = cursor.string().map_err(protocol_err)?;
        let program_count = cursor.u32().map_err(protocol_err)? as usize;
        if program_count > 1_000_000 {
            return Err(RpcError::Protocol(format!(
                "malformed worker response: too many programs ({program_count})"
            )));
        }
        let mut programs = Vec::with_capacity(program_count);
        for _ in 0..program_count {
            let index = cursor.i32().map_err(protocol_err)?;
            let name = cursor.string().map_err(protocol_err)?;
            programs.push(PluginProgram { index, name });
        }
        lists.push(PluginProgramList { id, name, programs });
    }
    Ok(PluginProgramsInfo { units, lists })
}

fn decode_bus_dir(
    cursor: &mut Cursor<'_>,
    is_input: bool,
) -> std::result::Result<Vec<PluginBusInfo>, RpcError> {
    let count = cursor.u32().map_err(protocol_err)? as usize;
    if count > 10_000 {
        return Err(RpcError::Protocol(format!(
            "malformed worker response: too many buses ({count})"
        )));
    }
    let mut buses = Vec::with_capacity(count);
    for _ in 0..count {
        let index = cursor.u32().map_err(protocol_err)?;
        let name = cursor.string().map_err(protocol_err)?;
        let channels = cursor.u32().map_err(protocol_err)?;
        let bus_type = cursor.u32().map_err(protocol_err)?;
        let flags = cursor.u32().map_err(protocol_err)?;
        let speaker_arrangement = cursor.u64().map_err(protocol_err)?;
        buses.push(PluginBusInfo {
            index,
            name,
            channels,
            bus_type,
            flags,
            speaker_arrangement,
            is_input,
        });
    }
    Ok(buses)
}

fn decode_buses(body: &[u8]) -> std::result::Result<PluginBusLayout, RpcError> {
    let mut cursor = Cursor::new(body);
    let inputs = decode_bus_dir(&mut cursor, true)?;
    let outputs = decode_bus_dir(&mut cursor, false)?;
    Ok(PluginBusLayout { inputs, outputs })
}

/// ワーカー実行ファイルとして自分自身を起動されたときの stdio ループ。
///
/// 親プロセスからフレーム化リクエストを受け取り、1 つの参照プラグインを
/// ホストして応答する。`SimulateCrash` では実際に `abort()` してプロセスを
/// 落とす（クラッシュ隔離テスト用）。
pub fn run_worker_stdio() {
    let stdin = std::io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut writer = BufWriter::new(stdout.lock());
    let mut plugin: Option<MockPlugin> = None;

    while let Ok(Some((kind, payload))) = read_request(&mut reader) {
        let response = handle_worker_request(&mut plugin, kind, &payload);
        match response {
            Ok(body) => {
                if write_response(&mut writer, 0, &body).is_err() {
                    break;
                }
            }
            Err(message) => {
                if write_response(&mut writer, 1, message.as_bytes()).is_err() {
                    break;
                }
            }
        }
        if kind == CMD_SHUTDOWN {
            break;
        }
    }
}

fn handle_worker_request(
    plugin: &mut Option<MockPlugin>,
    kind: u32,
    payload: &[u8],
) -> std::result::Result<Vec<u8>, String> {
    match kind {
        CMD_LOAD => {
            let mut cursor = Cursor::new(payload);
            let format_byte = cursor.u8().map_err(|e| e.to_string())?;
            let format = PluginFormat::from_code(format_byte)
                .ok_or_else(|| format!("unknown plugin format code {format_byte}"))?;
            let latency_hint = cursor.u32().map_err(|e| e.to_string())?;
            let id = cursor.string().map_err(|e| e.to_string())?;
            let state = cursor.bytes().map_err(|e| e.to_string())?;
            let descriptor = PluginDescriptor::new(id.clone(), id, format, latency_hint);
            let loaded = MockPlugin::new(
                &descriptor,
                if state.is_empty() { None } else { Some(state) },
            )
            .map_err(|e| e.to_string())?;
            let mut body = Vec::new();
            put_u32(&mut body, loaded.latency_samples());
            *plugin = Some(loaded);
            Ok(body)
        }
        CMD_PROCESS => {
            let p = plugin
                .as_mut()
                .ok_or_else(|| "plugin is not loaded".to_string())?;
            let mut cursor = Cursor::new(payload);
            let sample_rate = cursor.u32().map_err(|e| e.to_string())?;
            let channels = cursor.u16().map_err(|e| e.to_string())?;
            let frames = cursor.u32().map_err(|e| e.to_string())? as usize;
            let events = decode_events(&mut cursor).map_err(|e| e.to_string())?;
            let audio_bytes = cursor.remaining();
            let expected = frames
                .checked_mul(channels as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or_else(|| "audio payload size overflow".to_string())?;
            if audio_bytes.len() != expected {
                return Err(format!(
                    "audio payload length {} does not match frames {frames} * channels {channels}",
                    audio_bytes.len()
                ));
            }
            let mut samples = Vec::with_capacity(frames * channels as usize);
            for chunk in audio_bytes.as_chunks::<4>().0 {
                samples.push(f32::from_le_bytes(*chunk));
            }
            p.process(&mut samples, channels, sample_rate, &events)
                .map_err(|e| e.to_string())?;
            let mut body = Vec::with_capacity(samples.len() * 4);
            for s in samples {
                body.extend_from_slice(&s.to_le_bytes());
            }
            Ok(body)
        }
        CMD_SAVE_STATE => {
            let p = plugin
                .as_ref()
                .ok_or_else(|| "plugin is not loaded".to_string())?;
            Ok(p.save_state())
        }
        CMD_LOAD_STATE => {
            let p = plugin
                .as_mut()
                .ok_or_else(|| "plugin is not loaded".to_string())?;
            let mut cursor = Cursor::new(payload);
            let state = cursor.bytes().map_err(|e| e.to_string())?;
            p.load_state(state).map_err(|e| e.to_string())?;
            Ok(Vec::new())
        }
        CMD_SET_PARAM => {
            let p = plugin
                .as_mut()
                .ok_or_else(|| "plugin is not loaded".to_string())?;
            let mut cursor = Cursor::new(payload);
            let key = cursor.string().map_err(|e| e.to_string())?;
            let value = cursor.f64().map_err(|e| e.to_string())?;
            p.set_parameter(&key, value).map_err(|e| e.to_string())?;
            Ok(Vec::new())
        }
        CMD_SIMULATE_CRASH => {
            // 意図的な異常終了。親側はパイプ切断を検出してクラッシュを観測する。
            std::process::abort();
        }
        CMD_SHUTDOWN => Ok(Vec::new()),
        other => Err(format!("unknown worker command {other}")),
    }
}
