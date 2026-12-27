// KSS CLAP worker: loads a CLAP plugin (intended: sfizz.clap) in a
// dedicated child process, feeds it MIDI note events, writes a WAV and
// optionally saves/loads the plugin state. The Rust host spawns this
// binary per render, so a plugin crash/abort only kills this process.
//
// Usage:
//   kss-clap-worker <plugin.clap> <instrument.sfz> <out.wav> <sample_rate>
//                   <frames> <events.txt|-> [state_in.bin|-] [state_out.bin|-]
//
// events.txt lines: "<frame> on <note> <velocity_1_127>"
//                   "<frame> off <note> 0"
// Stdout key lines (parsed by the Rust host):
//   latency_samples=<n>
//   peak=<f> rms=<f>
//   state_save=<true|false> bytes=<n>
// Exit codes: 0 ok, 2 usage, 3..15 load/process failures (see stderr).
// Env KSS_CLAP_WORKER_CRASH=1 forces abort() (crash-isolation tests).
#if defined(_WIN32)
#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef _CRT_SECURE_NO_WARNINGS
#define _CRT_SECURE_NO_WARNINGS
#endif
#endif
#include <algorithm>
#include <clap/clap.h>
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <dlfcn.h>
#endif
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <mutex>
#include <sstream>
#include <string>
#include <vector>

namespace {
void* load_library(const std::string& path, std::string& error) {
#if defined(_WIN32)
    HMODULE handle = LoadLibraryA(path.c_str());
    if (!handle) {
        DWORD code = GetLastError();
        char buf[256];
        std::snprintf(buf, sizeof(buf), "LoadLibrary failed with error %lu", (unsigned long)code);
        error = buf;
    }
    return reinterpret_cast<void*>(handle);
#else
    void* handle = dlopen(path.c_str(), RTLD_NOW | RTLD_LOCAL);
    if (!handle) {
        const char* msg = dlerror();
        error = msg ? msg : "dlopen failed";
    }
    return handle;
#endif
}

void* load_symbol(void* handle, const char* name) {
#if defined(_WIN32)
    return reinterpret_cast<void*>(GetProcAddress(static_cast<HMODULE>(handle), name));
#else
    return dlsym(handle, name);
#endif
}

void close_library(void* handle) {
#if defined(_WIN32)
    if (handle) FreeLibrary(static_cast<HMODULE>(handle));
#else
    if (handle) dlclose(handle);
#endif
}
} // namespace

struct HostCtx {
    const clap_plugin_t* plugin = nullptr;
    std::atomic<bool> callback_requested{false};
    std::mutex log_mutex;
    std::vector<std::string> logs;
};
static HostCtx* ctx_of(const clap_host_t* h) { return static_cast<HostCtx*>(h->host_data); }
static const void* CLAP_ABI host_get_extension(const clap_host_t* host, const char* id);
static void CLAP_ABI host_request_restart(const clap_host_t*) {}
static void CLAP_ABI host_request_process(const clap_host_t*) {}
static void CLAP_ABI host_request_callback(const clap_host_t* host) {
    if (HostCtx* c = ctx_of(host)) c->callback_requested.store(true);
}
static clap_host_t make_host(HostCtx* ctx) {
    clap_host_t h{};
    h.clap_version = CLAP_VERSION;
    h.host_data = ctx;
    h.name = "kss-clap-worker";
    h.vendor = "Kernel Sound Studio";
    h.url = "https://example.invalid";
    h.version = "0.1.0";
    h.get_extension = host_get_extension;
    h.request_restart = host_request_restart;
    h.request_process = host_request_process;
    h.request_callback = host_request_callback;
    return h;
}
static bool CLAP_ABI tc_is_main(const clap_host_t*) { return true; }
static bool CLAP_ABI tc_is_audio(const clap_host_t*) { return true; }
static const clap_host_thread_check_t kThreadCheck = { tc_is_main, tc_is_audio };
static void CLAP_ABI host_log(const clap_host_t* host, clap_log_severity sev, const char* msg) {
    HostCtx* c = ctx_of(host);
    std::lock_guard<std::mutex> lock(c->log_mutex);
    char buf[64];
    std::snprintf(buf, sizeof(buf), "[log %d] ", (int)sev);
    c->logs.push_back(std::string(buf) + (msg ? msg : ""));
    std::fprintf(stderr, "[plugin %d] %s\n", (int)sev, msg ? msg : "");
}
static const clap_host_log_t kLog = { host_log };
static void CLAP_ABI params_rescan(const clap_host_t*, clap_param_rescan_flags) {}
static void CLAP_ABI params_clear(const clap_host_t*, clap_id, clap_param_clear_flags) {}
static void CLAP_ABI params_request_flush(const clap_host_t*) {}
static const clap_host_params_t kParams = { params_rescan, params_clear, params_request_flush };
static void CLAP_ABI state_mark_dirty(const clap_host_t*) {}
static const clap_host_state_t kHostState = { state_mark_dirty };
static uint32_t CLAP_ABI note_ports_dialects(const clap_host_t*) {
    return CLAP_NOTE_DIALECT_CLAP | CLAP_NOTE_DIALECT_MIDI;
}
static void CLAP_ABI note_ports_rescan(const clap_host_t*, uint32_t) {}
static const clap_host_note_ports_t kNotePorts = { note_ports_dialects, note_ports_rescan };
static void CLAP_ABI note_name_changed(const clap_host_t*) {}
static const clap_host_note_name_t kNoteName = { note_name_changed };
static void CLAP_ABI tail_changed(const clap_host_t*) {}
static const clap_host_tail_t kTail = { tail_changed };
static const void* CLAP_ABI host_get_extension(const clap_host_t* host, const char* id) {
    (void)host;
    if (!std::strcmp(id, CLAP_EXT_THREAD_CHECK)) return &kThreadCheck;
    if (!std::strcmp(id, CLAP_EXT_LOG)) return &kLog;
    if (!std::strcmp(id, CLAP_EXT_PARAMS)) return &kParams;
    if (!std::strcmp(id, CLAP_EXT_STATE)) return &kHostState;
    if (!std::strcmp(id, CLAP_EXT_NOTE_PORTS)) return &kNotePorts;
    if (!std::strcmp(id, CLAP_EXT_NOTE_NAME)) return &kNoteName;
    if (!std::strcmp(id, CLAP_EXT_TAIL)) return &kTail;
    return nullptr;
}
struct InStream { const std::string* data; size_t pos; };
static int64_t CLAP_ABI stream_read(const clap_istream_t* s, void* buf, uint64_t size) {
    auto* in = static_cast<InStream*>(s->ctx);
    if (in->pos >= in->data->size()) return 0;
    uint64_t n = std::min<uint64_t>(size, in->data->size() - in->pos);
    std::memcpy(buf, in->data->data() + in->pos, n);
    in->pos += n;
    return (int64_t)n;
}
struct OutStream { std::string data; };
static int64_t CLAP_ABI stream_write(const clap_ostream_t* s, const void* buf, uint64_t size) {
    auto* out = static_cast<OutStream*>(s->ctx);
    out->data.append(static_cast<const char*>(buf), size);
    return (int64_t)size;
}
static void put_u64(std::string& s, uint64_t v) { for (int i=0;i<8;i++) s.push_back((char)(v>>(8*i))); }
static void put_i32(std::string& s, int32_t v) { for (int i=0;i<4;i++) s.push_back((char)((uint64_t)(uint32_t)v>>(8*i))); }
static void put_i16(std::string& s, int16_t v) { for (int i=0;i<2;i++) s.push_back((char)((uint64_t)(uint16_t)v>>(8*i))); }
static void put_u32(std::string& s, uint32_t v) { for (int i=0;i<4;i++) s.push_back((char)(v>>(8*i))); }
static void put_f32(std::string& s, float f) { uint32_t b; std::memcpy(&b,&f,4); put_u32(s,b); }
static void put_path(std::string& s, const std::string& p) {
    put_i32(s, (int32_t)(p.size()+1));
    s.append(p); s.push_back('\0');
}
// sfizz CLAP state format v6 (observed from sfizz 1.2.x / nightly UI builds).
// Only used when no state_in file is supplied.
static std::string default_state(const std::string& sfz_path) {
    std::string s;
    put_u64(s, 6);
    put_path(s, sfz_path);
    put_f32(s, 0.0f);
    put_i32(s, 64);
    put_i32(s, 0);
    put_i32(s, 8192);
    put_path(s, "");
    put_i32(s, 60);
    put_f32(s, 440.0f);
    put_f32(s, 0.0f);
    put_i32(s, 2);
    put_i32(s, 1);
    put_i32(s, 10);
    put_i32(s, 3);
    put_i16(s, 0);
    put_i32(s, -1);
    put_u32(s, 0);
    put_path(s, "");
    put_i16(s, 0);
    put_i16(s, 1);
    put_f32(s, 0.0f);
    put_f32(s, 0.0f);
    return s;
}
struct EventList { std::vector<clap_event_note_t> events; };
static uint32_t CLAP_ABI in_size(const clap_input_events_t* l) {
    return (uint32_t)static_cast<EventList*>(l->ctx)->events.size();
}
static const clap_event_header_t* CLAP_ABI in_get(const clap_input_events_t* l, uint32_t i) {
    return &static_cast<EventList*>(l->ctx)->events[i].header;
}
static bool CLAP_ABI out_push(const clap_output_events_t*, const clap_event_header_t*) { return true; }
struct TimedNote { uint32_t frame; bool on; int16_t key; double velocity; };
static void write_wav(const char* path, const std::vector<float>& l, const std::vector<float>& r, uint32_t sr) {
    uint32_t n = (uint32_t)l.size();
    std::ofstream f(path, std::ios::binary);
    auto w32 = [&](uint32_t v){ char b[4]; for(int i=0;i<4;i++) b[i]=(char)(v>>(8*i)); f.write(b,4); };
    auto w16 = [&](uint16_t v){ char b[2]; for(int i=0;i<2;i++) b[i]=(char)(v>>(8*i)); f.write(b,2); };
    f.write("RIFF",4); w32(36 + n*4); f.write("WAVE",4);
    f.write("fmt ",4); w32(16); w16(1); w16(2); w32(sr); w32(sr*4); w16(4); w16(16);
    f.write("data",4); w32(n*4);
    for (uint32_t i=0;i<n;i++) {
        float lv = std::fmax(-1.0f, std::fmin(1.0f, l[i]));
        float rv = std::fmax(-1.0f, std::fmin(1.0f, r[i]));
        w16((uint16_t)(int16_t)std::lrintf(lv*32767.0f));
        w16((uint16_t)(int16_t)std::lrintf(rv*32767.0f));
    }
}
int main(int argc, char** argv) {
    if (argc > 1 && (std::strcmp(argv[1], "--help") == 0 || std::strcmp(argv[1], "-h") == 0)) {
        std::printf(
            "kss-clap-worker: KSS CLAP offline render worker\n"
            "Usage: %s <plugin.clap> <instrument.sfz> <out.wav> <sample_rate> <frames> "
            "<events.txt|-> [state_in.bin|-] [state_out.bin|-]\n",
            argv[0]);
        return 0;
    }
    const char* crash_env = std::getenv("KSS_CLAP_WORKER_CRASH");
    if (crash_env && std::strcmp(crash_env, "1") == 0) {
        std::fprintf(stderr, "kss-clap-worker: forced crash via KSS_CLAP_WORKER_CRASH\n");
        std::fflush(stderr);
        std::abort();
    }
    if (argc < 7) {
        std::fprintf(stderr, "usage: %s <plugin.clap> <instrument.sfz> <out.wav> <sample_rate> <frames> <events.txt|-> [state_in.bin|-] [state_out.bin|-]\n", argv[0]);
        return 2;
    }
    const char* plugin_path = argv[1];
    const std::string sfz_path = argv[2];
    const char* out_path = argv[3];
    uint32_t sr = (uint32_t)std::strtoul(argv[4], nullptr, 10);
    uint32_t total_frames = (uint32_t)std::strtoul(argv[5], nullptr, 10);
    const std::string events_path = argv[6];
    const std::string state_in = argc > 7 ? argv[7] : "-";
    const std::string state_out = argc > 8 ? argv[8] : "-";
    if (sr == 0 || total_frames == 0) { std::fprintf(stderr, "bad sample_rate/frames\n"); return 2; }

    std::vector<TimedNote> notes;
    if (events_path != "-") {
        std::ifstream ef(events_path);
        if (!ef) { std::fprintf(stderr, "cannot open events file %s\n", events_path.c_str()); return 2; }
        std::string line;
        while (std::getline(ef, line)) {
            if (line.empty()) continue;
            std::istringstream iss(line);
            uint32_t frame; std::string kind; int key; int vel = 0;
            if (!(iss >> frame >> kind >> key)) continue;
            if (kind == "on") { iss >> vel; notes.push_back({frame, true, (int16_t)key, vel / 127.0}); }
            else if (kind == "off") { notes.push_back({frame, false, (int16_t)key, 0.0}); }
        }
        std::sort(notes.begin(), notes.end(), [](const TimedNote& a, const TimedNote& b){ return a.frame < b.frame; });
    }

    std::string load_error;
    void* handle = load_library(plugin_path, load_error);
    if (!handle) { std::fprintf(stderr, "plugin load failed: %s\n", load_error.c_str()); return 3; }
    auto entry = (const clap_plugin_entry_t*)load_symbol(handle, "clap_entry");
    if (!entry) { std::fprintf(stderr, "no clap_entry\n"); return 4; }
    if (!entry->init(plugin_path)) { std::fprintf(stderr, "entry init failed\n"); return 5; }
    auto get_factory = (const clap_plugin_factory_t*(*)(const char*))entry->get_factory;
    auto factory = get_factory(CLAP_PLUGIN_FACTORY_ID);
    if (!factory) { std::fprintf(stderr, "no plugin factory\n"); return 6; }
    auto desc = factory->get_plugin_descriptor(factory, 0);
    if (!desc) { std::fprintf(stderr, "no plugin descriptor\n"); return 7; }
    HostCtx ctx;
    clap_host_t host = make_host(&ctx);
    const clap_plugin_t* plugin = factory->create_plugin(factory, &host, desc->id);
    if (!plugin) { std::fprintf(stderr, "create_plugin failed\n"); return 8; }
    ctx.plugin = plugin;
    if (!plugin->init(plugin)) { std::fprintf(stderr, "plugin init failed\n"); return 9; }

    std::string state;
    if (state_in == "-") {
        state = default_state(sfz_path);
    } else {
        std::ifstream f(state_in, std::ios::binary);
        if (!f) { std::fprintf(stderr, "cannot open state_in %s\n", state_in.c_str()); return 10; }
        state.assign(std::istreambuf_iterator<char>(f), std::istreambuf_iterator<char>());
    }
    auto* state_ext = (const clap_plugin_state_t*)plugin->get_extension(plugin, CLAP_EXT_STATE);
    if (!state_ext) { std::fprintf(stderr, "no state ext\n"); return 10; }
    InStream in_state{&state, 0};
    clap_istream_t ist{&in_state, stream_read};
    bool loaded = state_ext->load(plugin, &ist);
    std::printf("state_load=%s bytes=%zu\n", loaded ? "true" : "false", state.size());
    if (!loaded) return 11;

    auto* render_ext = (const clap_plugin_render_t*)plugin->get_extension(plugin, CLAP_EXT_RENDER);
    if (render_ext) render_ext->set(plugin, CLAP_RENDER_OFFLINE);
    auto* ports = (const clap_plugin_audio_ports_t*)plugin->get_extension(plugin, CLAP_EXT_AUDIO_PORTS);
    if (!ports || ports->count(plugin, false) == 0) { std::fprintf(stderr, "no audio out ports\n"); return 12; }

    const uint32_t max_block = 1024;
    if (!plugin->activate(plugin, sr, 1, max_block)) { std::fprintf(stderr, "activate failed\n"); return 13; }
    uint32_t latency = 0;
    if (auto* lat = (const clap_plugin_latency_t*)plugin->get_extension(plugin, CLAP_EXT_LATENCY)) {
        latency = lat->get(plugin);
    }
    std::printf("latency_samples=%u\n", latency);
    std::fflush(stdout);
    if (!plugin->start_processing(plugin)) { std::fprintf(stderr, "start_processing failed\n"); return 14; }

    std::vector<float> left(total_frames, 0.0f), right(total_frames, 0.0f);
    uint32_t pos = 0;
    size_t note_idx = 0;
    while (pos < total_frames) {
        uint32_t frames = std::min(max_block, total_frames - pos);
        EventList evlist;
        while (note_idx < notes.size() && notes[note_idx].frame < pos + frames) {
            const auto& tn = notes[note_idx];
            if (tn.frame >= pos) {
                clap_event_note_t ev{};
                ev.header.size = sizeof(ev);
                ev.header.time = tn.frame - pos;
                ev.header.space_id = CLAP_CORE_EVENT_SPACE_ID;
                ev.header.type = tn.on ? CLAP_EVENT_NOTE_ON : CLAP_EVENT_NOTE_OFF;
                ev.note_id = -1; ev.port_index = 0; ev.channel = 0;
                ev.key = tn.key; ev.velocity = tn.velocity;
                evlist.events.push_back(ev);
            }
            note_idx++;
        }
        std::sort(evlist.events.begin(), evlist.events.end(),
                  [](const clap_event_note_t& a, const clap_event_note_t& b){ return a.header.time < b.header.time; });
        clap_input_events_t in_events{ &evlist, in_size, in_get };
        clap_output_events_t out_events{ nullptr, out_push };
        float* chans[2] = { left.data() + pos, right.data() + pos };
        clap_audio_buffer_t abuf{};
        abuf.data32 = chans; abuf.channel_count = 2; abuf.latency = 0; abuf.constant_mask = 0;
        clap_process_t proc{};
        proc.steady_time = pos;
        proc.frames_count = frames;
        proc.transport = nullptr;
        proc.audio_inputs = nullptr;
        proc.audio_outputs = &abuf;
        proc.audio_inputs_count = 0;
        proc.audio_outputs_count = 1;
        proc.in_events = &in_events;
        proc.out_events = &out_events;
        clap_process_status st = plugin->process(plugin, &proc);
        if (st == CLAP_PROCESS_ERROR) { std::fprintf(stderr, "process error at frame %u\n", pos); return 15; }
        if (ctx.callback_requested.exchange(false)) plugin->on_main_thread(plugin);
        pos += frames;
    }

    double sum_sq = 0.0; float peak = 0.0f;
    for (uint32_t i=0;i<total_frames;i++) {
        float a = std::fabs(left[i]), b = std::fabs(right[i]);
        if (a > peak) peak = a;
        if (b > peak) peak = b;
        sum_sq += (double)left[i]*left[i] + (double)right[i]*right[i];
    }
    double rms = std::sqrt(sum_sq / (2.0 * total_frames));
    std::printf("peak=%.6f rms=%.6f\n", (double)peak, rms);
    write_wav(out_path, left, right, sr);

    auto* state_ext2 = (const clap_plugin_state_t*)plugin->get_extension(plugin, CLAP_EXT_STATE);
    OutStream out_state;
    clap_ostream_t ost{&out_state, stream_write};
    bool saved = state_ext2 && state_ext2->save(plugin, &ost);
    std::printf("state_save=%s bytes=%zu\n", saved ? "true" : "false", out_state.data.size());
    if (saved && state_out != "-") {
        std::ofstream of(state_out, std::ios::binary);
        if (!of) { std::fprintf(stderr, "cannot write state_out %s\n", state_out.c_str()); return 16; }
        of.write(out_state.data.data(), (std::streamsize)out_state.data.size());
    }
    plugin->stop_processing(plugin);
    plugin->deactivate(plugin);
    plugin->destroy(plugin);
    entry->deinit();
    close_library(handle);
    std::fflush(stdout);
    return 0;
}
