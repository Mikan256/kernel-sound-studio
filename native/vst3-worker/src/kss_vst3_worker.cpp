// KSS VST3 worker: hosts one VST3 plugin (bundle directory or module file)
// behind the same framed stdio protocol as kss-plugin-worker.
//
// Protocol (all little endian; see crates/kss-plugin-host/src/protocol.rs):
//   request:  u32 kind, u32 len, payload[len]
//   response: u8 status, u32 len, payload[len]
//   1 LOAD:           u8 format(=2), u32 latency_hint, str id(path), bytes state
//                     -> u32 latency_samples
//   2 PROCESS:        u32 sample_rate, u16 channels, u32 frames,
//                     events[], f32 samples[frames*channels]
//                     -> f32 samples[frames*channels]
//   3 SAVE_STATE:     -> bytes state
//   4 LOAD_STATE:     bytes state -> empty
//   5 SET_PARAM:      str key, f64 value -> empty
//   6 SIMULATE_CRASH: abort() (intentional; parent observes EOF)
//   7 SHUTDOWN:       empty
//
// State blob written by SAVE_STATE:
//   "KSSVST3\0" u32 version(=1), u32 comp_len comp, u32 ctrl_len ctrl
// LOAD/LOAD_STATE also accepts a raw VST3 component state (e.g. a .vststate
// file or the sfizz v6 session state) for interoperability.
//
// Env KSS_VST3_WORKER_CRASH=1 makes the worker abort at startup (test only).
#include <algorithm>
#include <cctype>
#include <iostream>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <memory>
#include <string>
#include <vector>

#include "pluginterfaces/base/funknownimpl.h"
#include "pluginterfaces/base/ibstream.h"
#include "pluginterfaces/vst/ivstaudioprocessor.h"
#include "pluginterfaces/vst/ivstcomponent.h"
#include "pluginterfaces/vst/ivsteditcontroller.h"
#include "pluginterfaces/vst/ivstevents.h"
#include "pluginterfaces/vst/ivstparameterchanges.h"
#include "pluginterfaces/vst/vstspeaker.h"
#include "public.sdk/source/vst/hosting/hostclasses.h"
#include "public.sdk/source/vst/hosting/module.h"
#include "public.sdk/source/vst/hosting/eventlist.h"
#include "public.sdk/source/vst/hosting/parameterchanges.h"
#include "public.sdk/source/vst/hosting/plugprovider.h"
#include "public.sdk/source/vst/utility/memoryibstream.h"

using namespace Steinberg;
using namespace Steinberg::Vst;

namespace {

constexpr uint32_t CMD_LOAD = 1;
constexpr uint32_t CMD_PROCESS = 2;
constexpr uint32_t CMD_SAVE_STATE = 3;
constexpr uint32_t CMD_LOAD_STATE = 4;
constexpr uint32_t CMD_SET_PARAM = 5;
constexpr uint32_t CMD_SIMULATE_CRASH = 6;
constexpr uint32_t CMD_SHUTDOWN = 7;

constexpr uint32_t kFormatVst3 = 2;
constexpr int32 kMaxBlock = 4096;
constexpr size_t kMaxPayload = 64u * 1024u * 1024u;

struct ReadCursor {
    const uint8_t* data;
    size_t len;
    size_t pos = 0;
    bool take(size_t n, const uint8_t*& out) {
        if (n > len - pos) return false;
        out = data + pos;
        pos += n;
        return true;
    }
    bool u8(uint8_t& v) {
        const uint8_t* p;
        if (!take(1, p)) return false;
        v = p[0];
        return true;
    }
    bool u16(uint16_t& v) {
        const uint8_t* p;
        if (!take(2, p)) return false;
        v = (uint16_t)(p[0] | (p[1] << 8));
        return true;
    }
    bool u32(uint32_t& v) {
        const uint8_t* p;
        if (!take(4, p)) return false;
        v = (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) |
            ((uint32_t)p[3] << 24);
        return true;
    }
    bool f64(double& v) {
        const uint8_t* p;
        if (!take(8, p)) return false;
        uint64_t bits = 0;
        for (int i = 0; i < 8; i++) bits |= (uint64_t)p[i] << (8 * i);
        std::memcpy(&v, &bits, 8);
        return true;
    }
    bool str(std::string& s) {
        uint16_t n;
        if (!u16(n)) return false;
        const uint8_t* p;
        if (!take(n, p)) return false;
        s.assign(reinterpret_cast<const char*>(p), n);
        return true;
    }
    bool bytes(std::vector<uint8_t>& b) {
        uint32_t n;
        if (!u32(n) || n > kMaxPayload) return false;
        const uint8_t* p;
        if (!take(n, p)) return false;
        b.assign(p, p + n);
        return true;
    }
    const uint8_t* remaining(size_t& n) const {
        n = len - pos;
        return data + pos;
    }
};

void put_u32(std::vector<uint8_t>& b, uint32_t v) {
    for (int i = 0; i < 4; i++) b.push_back((uint8_t)(v >> (8 * i)));
}

bool read_request(std::istream& in, uint32_t& kind, std::vector<uint8_t>& payload) {
    uint8_t head[8];
    if (!in.read(reinterpret_cast<char*>(head), 8)) return false;
    kind = (uint32_t)head[0] | ((uint32_t)head[1] << 8) | ((uint32_t)head[2] << 16) |
           ((uint32_t)head[3] << 24);
    uint32_t len = (uint32_t)head[4] | ((uint32_t)head[5] << 8) | ((uint32_t)head[6] << 16) |
                   ((uint32_t)head[7] << 24);
    if (len > kMaxPayload) return false;
    payload.resize(len);
    if (len && !in.read(reinterpret_cast<char*>(payload.data()), len)) return false;
    return true;
}

void write_response(std::ostream& out, uint8_t status, const void* data, size_t len) {
    uint8_t head[5];
    head[0] = status;
    uint32_t n = (uint32_t)len;
    for (int i = 0; i < 4; i++) head[1 + i] = (uint8_t)(n >> (8 * i));
    out.write(reinterpret_cast<const char*>(head), 5);
    if (len) out.write(reinterpret_cast<const char*>(data), len);
    out.flush();
}

void fail(std::ostream& out, const std::string& msg) {
    std::fprintf(stderr, "kss-vst3-worker: %s\n", msg.c_str());
    write_response(out, 1, msg.data(), msg.size());
}

// Minimal IComponentHandler + IComponentHandler2 implementation.
struct ComponentHandler : U::Implements<U::Directly<IComponentHandler, IComponentHandler2>> {
    std::atomic<int32_t> restart_flags{0};
    tresult PLUGIN_API beginEdit(ParamID) override { return kResultOk; }
    tresult PLUGIN_API performEdit(ParamID, ParamValue) override { return kResultOk; }
    tresult PLUGIN_API endEdit(ParamID) override { return kResultOk; }
    tresult PLUGIN_API restartComponent(int32 flags) override {
        restart_flags.fetch_or(flags);
        return kResultOk;
    }
    tresult PLUGIN_API setDirty(TBool) override { return kResultOk; }
    tresult PLUGIN_API requestOpenEditor(FIDString) override { return kResultOk; }
    tresult PLUGIN_API startGroupEdit() override { return kResultOk; }
    tresult PLUGIN_API finishGroupEdit() override { return kResultOk; }
};

struct NoteEvent {
    uint32_t frame;
    bool on;
    uint8_t note;
    uint8_t velocity;
};

struct Bus {
    int32_t index = 0;
    int32_t channels = 0;
    bool is_input = false;
    std::vector<std::vector<float>> channel_data;
    std::vector<float*> channel_ptrs;
};

struct Plugin {
    VST3::Hosting::Module::Ptr module;
    std::unique_ptr<PlugProvider> provider;
    IPtr<IComponent> component;
    IPtr<IEditController> controller;
    IPtr<IAudioProcessor> processor;
    bool controller_is_component = false;
    Vst::HostApplication host_app;
    ComponentHandler handler;
    std::string path;
    std::string class_name;

    std::vector<Bus> input_buses;
    std::vector<Bus> output_buses;
    bool active = false;
    bool processing = false;
    uint32_t sample_rate = 0;
    uint16_t req_channels = 0;
    int64_t project_time_samples = 0;
    std::map<ParamID, double> pending_params;

    ~Plugin() { shutdown(); }

    void shutdown() {
        if (processor && processing) {
            processor->setProcessing(false);
            processing = false;
        }
        if (component && active) {
            component->setActive(false);
            active = false;
        }
        if (controller) {
            controller->setComponentHandler(nullptr);
        }
        // PlugProvider releases component/controller and terminates them
        // (including a separately created controller).
        provider.reset();
        controller = nullptr;
        processor = nullptr;
        component = nullptr;
        // Module unloads the shared library on destruction.
        module.reset();
    }

    bool load(const std::string& plugin_path, const std::vector<uint8_t>& initial_state,
              uint32_t& latency_out, std::string& error) {
        path = plugin_path;
        std::string err;
        module = VST3::Hosting::Module::create(plugin_path, err);
        if (!module) {
            error = "failed to load VST3 module " + plugin_path + ": " +
                    (err.empty() ? "unknown error" : err);
            return false;
        }
        const auto& factory = module->getFactory();
        VST3::Hosting::ClassInfo chosen;
        bool found = false;
        for (const auto& info : factory.classInfos()) {
            if (info.category() == "Audio Module Class") {
                chosen = info;
                found = true;
                break;
            }
        }
        if (!found) {
            error = "no Audio Module Class in " + plugin_path;
            return false;
        }
        class_name = chosen.name();
        Vst::PluginContextFactory::instance().setPluginContext(&host_app);
        provider = std::make_unique<PlugProvider>(factory, chosen, true);
        if (!provider->initialize()) {
            error = "failed to initialize plugin " + chosen.name();
            return false;
        }
        component = provider->getComponentPtr();
        controller = provider->getControllerPtr();
        if (!component) {
            error = "plugin has no IComponent";
            return false;
        }
        controller_is_component = controller && U::cast<IComponent>(controller) == component;
        if (controller) {
            controller->setComponentHandler(&handler);
        }
        processor = U::cast<IAudioProcessor>(component);
        if (!processor) {
            error = "plugin has no IAudioProcessor";
            return false;
        }
        // Query and report latency after initialization.
        int32_t lat = processor->getLatencySamples();
        latency_out = lat > 0 ? (uint32_t)lat : 0u;

        if (!initial_state.empty()) {
            if (!apply_state(initial_state, error)) return false;
        }
        return true;
    }

    bool set_state_stream(const std::vector<uint8_t>& data, bool component_only, std::string& error) {
        ResizableMemoryIBStream stream(data.size());
        int32 written = 0;
        if (!data.empty()) stream.write(const_cast<uint8_t*>(data.data()), (int32)data.size(), &written);
        stream.rewind();
        tresult res = component->setState(&stream);
        if (res != kResultOk) {
            error = "component setState failed";
            return false;
        }
        if (controller) {
            stream.rewind();
            tresult cres = controller->setComponentState(&stream);
            if (controller_is_component) {
                if (cres != kResultOk && cres != kNotImplemented && cres != kResultFalse) {
                    // clap-wrapper may return kNotImplemented for single component.
                }
            } else if (cres != kResultOk) {
                error = "controller setComponentState failed";
                return false;
            }
        }
        (void)component_only;
        return true;
    }

    bool apply_state(const std::vector<uint8_t>& bytes, std::string& error) {
        static const uint8_t magic[8] = {'K', 'S', 'S', 'V', 'S', 'T', '3', 0};
        if (bytes.size() >= 16 && std::memcmp(bytes.data(), magic, 8) == 0) {
            ReadCursor c{bytes.data() + 8, bytes.size() - 8};
            uint32_t version = 0, comp_len = 0, ctrl_len = 0;
            if (!c.u32(version) || version != 1) {
                error = "unsupported KSSVST3 state version";
                return false;
            }
            const uint8_t* comp_data;
            if (!c.u32(comp_len) || !c.take(comp_len, comp_data)) {
                error = "truncated KSSVST3 component state";
                return false;
            }
            const uint8_t* ctrl_data;
            if (!c.u32(ctrl_len)) {
                error = "truncated KSSVST3 controller state header";
                return false;
            }
            if (ctrl_len > 0 && !c.take(ctrl_len, ctrl_data)) {
                error = "truncated KSSVST3 controller state";
                return false;
            }
            std::vector<uint8_t> comp(comp_data, comp_data + comp_len);
            if (!set_state_stream(comp, true, error)) return false;
            if (ctrl_len > 0 && controller) {
                std::vector<uint8_t> ctrl(ctrl_data, ctrl_data + ctrl_len);
                ResizableMemoryIBStream cstream(ctrl.size());
                int32 written = 0;
                cstream.write(ctrl.data(), (int32)ctrl.size(), &written);
                cstream.rewind();
                tresult res = controller->setState(&cstream);
                if (res != kResultOk && res != kNotImplemented) {
                    error = "controller setState failed";
                    return false;
                }
            }
            return true;
        }
        // Raw VST3 component state (e.g. .vststate or sfizz v6 session state).
        return set_state_stream(bytes, true, error);
    }

    void deactivate() {
        if (processor && processing) {
            processor->setProcessing(false);
            processing = false;
        }
        if (component && active) {
            component->setActive(false);
            active = false;
        }
        input_buses.clear();
        output_buses.clear();
        sample_rate = 0;
        req_channels = 0;
    }

    void build_buses(int32 dir, bool is_input, std::string& error) {
        int32 count = component->getBusCount(MediaTypes::kAudio, dir);
        auto& list = is_input ? input_buses : output_buses;
        list.clear();
        for (int32 i = 0; i < count; i++) {
            BusInfo info{};
            if (component->getBusInfo(MediaTypes::kAudio, dir, i, info) != kResultOk) {
                error = "getBusInfo failed";
                return;
            }
            Bus bus;
            bus.index = i;
            bus.channels = info.channelCount > 0 ? info.channelCount : 0;
            bus.is_input = is_input;
            if (bus.channels > 0) {
                bus.channel_data.assign(bus.channels, std::vector<float>(kMaxBlock, 0.0f));
                bus.channel_ptrs.resize(bus.channels);
                for (int32 c = 0; c < bus.channels; c++)
                    bus.channel_ptrs[c] = bus.channel_data[c].data();
            }
            list.push_back(std::move(bus));
        }
    }

    std::vector<AudioBusBuffers> make_audio_buffers(std::vector<Bus>& buses) {
        std::vector<AudioBusBuffers> out(buses.size());
        for (size_t i = 0; i < buses.size(); i++) {
            auto& b = out[i];
            b.numChannels = buses[i].channels;
            b.silenceFlags = 0;
            b.channelBuffers32 = buses[i].channels > 0 ? buses[i].channel_ptrs.data() : nullptr;
        }
        return out;
    }

    bool configure(uint32_t sr, uint16_t channels, std::string& error) {
        if (active && sample_rate == sr && req_channels == channels) return true;
        deactivate();
        build_buses(BusDirections::kInput, true, error);
        if (!error.empty()) return false;
        build_buses(BusDirections::kOutput, false, error);
        if (!error.empty()) return false;
        if (output_buses.empty()) {
            error = "plugin has no audio output bus";
            return false;
        }
        // Match requested channel count where the plugin supports it; otherwise
        // keep the plugin's default bus layout and remap after processing.
        auto arrangement_for = [](int32 ch) -> SpeakerArrangement {
            if (ch == 1) return SpeakerArr::kMono;
            return SpeakerArr::kStereo;
        };
        std::vector<SpeakerArrangement> in_arr(input_buses.size());
        std::vector<SpeakerArrangement> out_arr(output_buses.size());
        for (size_t i = 0; i < input_buses.size(); i++) {
            int32 ch = input_buses[i].channels;
            if (i == 0 && channels == 1 && ch == 2) ch = 1;
            in_arr[i] = arrangement_for(ch);
        }
        for (size_t i = 0; i < output_buses.size(); i++) {
            int32 ch = output_buses[i].channels;
            out_arr[i] = arrangement_for(ch);
        }
        if (!out_arr.empty()) {
            processor->setBusArrangements(in_arr.empty() ? nullptr : in_arr.data(),
                                          (int32)in_arr.size(), out_arr.data(),
                                          (int32)out_arr.size());
        }
        for (auto& b : input_buses) {
            if (component->activateBus(MediaTypes::kAudio, BusDirections::kInput, b.index, true) !=
                kResultOk) {
                // Some plugins report kResultFalse for unsupported activation; ignore.
            }
        }
        for (auto& b : output_buses) {
            component->activateBus(MediaTypes::kAudio, BusDirections::kOutput, b.index, true);
        }
        ProcessSetup setup{};
        setup.processMode = ProcessModes::kOffline;
        setup.symbolicSampleSize = SymbolicSampleSizes::kSample32;
        setup.maxSamplesPerBlock = kMaxBlock;
        setup.sampleRate = (SampleRate)sr;
        tresult setup_res = processor->setupProcessing(setup);
        if (setup_res != kResultOk) {
            setup.processMode = ProcessModes::kRealtime;
            setup_res = processor->setupProcessing(setup);
            if (setup_res != kResultOk) {
                error = "setupProcessing failed";
                return false;
            }
        }
        if (component->setActive(true) != kResultOk) {
            error = "setActive(true) failed";
            return false;
        }
        active = true;
        if (processor->setProcessing(true) != kResultOk) {
            error = "setProcessing(true) failed";
            return false;
        }
        processing = true;
        sample_rate = sr;
        req_channels = channels;
        return true;
    }

    bool process(uint32_t sr, uint16_t channels, uint32_t frames, const std::vector<NoteEvent>& events,
                 float* samples, std::string& error) {
        if (channels == 0 || (channels != 1 && channels != 2)) {
            error = "channels must be 1 or 2";
            return false;
        }
        if (!configure(sr, channels, error)) return false;
        const int32 ch = channels;
        const int32 out0_ch = output_buses[0].channels;
        static const int32 kNumOut = 1; // protocol is mono/stereo
        (void)kNumOut;

        int32 in_param_idx = 0;
        ParameterChanges input_params((int32)pending_params.size());
        for (auto& kv : pending_params) {
            int32 idx = 0;
            IParamValueQueue* q = input_params.addParameterData(kv.first, idx);
            if (q) {
                int32 pt = 0;
                q->addPoint(0, kv.second, pt);
            }
        }
        pending_params.clear();
        ParameterChanges output_params(0);

        size_t frame_pos = 0;
        while (frame_pos < frames) {
            const uint32_t chunk =
                (uint32_t)std::min<size_t>(kMaxBlock, frames - frame_pos);

            // Prepare input audio from interleaved input samples.
            if (!input_buses.empty()) {
                const int32 in0_ch = input_buses[0].channels;
                for (uint32_t f = 0; f < chunk; f++) {
                    size_t base = (frame_pos + f) * ch;
                    for (int32 c = 0; c < in0_ch; c++) {
                        float v;
                        if (in0_ch == ch) {
                            v = samples[base + c];
                        } else if (ch == 1 && in0_ch >= 2) {
                            v = samples[base];
                        } else if (in0_ch == 1) {
                            v = samples[base];
                        } else {
                            v = samples[base + std::min<int32>(c, ch - 1)];
                        }
                        input_buses[0].channel_data[c][f] = v;
                    }
                }
                for (auto& bus : input_buses) {
                    for (auto& cd : bus.channel_data) {
                        if (&cd != &bus.channel_data[0])
                            std::fill(cd.begin(), cd.begin() + chunk, 0.0f);
                    }
                }
            }
            // Clear all output buses.
            for (auto& bus : output_buses) {
                for (auto& cd : bus.channel_data)
                    std::fill(cd.begin(), cd.begin() + chunk, 0.0f);
            }

            EventList evlist;
            for (const auto& e : events) {
                if (e.frame < frame_pos || e.frame >= frame_pos + chunk) continue;
                Event ev{};
                ev.busIndex = 0;
                ev.sampleOffset = (int32)(e.frame - frame_pos);
                if (e.on) {
                    ev.type = Event::kNoteOnEvent;
                    ev.noteOn.channel = 0;
                    ev.noteOn.noteId = -1;
                    ev.noteOn.pitch = (float)e.note;
                    ev.noteOn.velocity = (float)e.velocity / 127.0f;
                    ev.noteOn.length = 0;
                    ev.noteOn.tuning = 0.0f;
                } else {
                    ev.type = Event::kNoteOffEvent;
                    ev.noteOff.channel = 0;
                    ev.noteOff.noteId = -1;
                    ev.noteOff.pitch = (float)e.note;
                    ev.noteOff.velocity = 0.0f;
                    ev.noteOff.tuning = 0.0f;
                }
                evlist.addEvent(ev);
            }

            ProcessContext ctx{};
            ctx.state = ProcessContext::kPlaying;
            ctx.sampleRate = (SampleRate)sr;
            ctx.projectTimeSamples = project_time_samples;
            ctx.continousTimeSamples = project_time_samples;
            ctx.systemTime = 0;
            ctx.projectTimeMusic = 0.0;
            ctx.tempo = 120.0;
            ctx.timeSigNumerator = 4;
            ctx.timeSigDenominator = 4;

            auto in_bufs = make_audio_buffers(input_buses);
            auto out_bufs = make_audio_buffers(output_buses);
            ProcessData data{};
            data.processMode = ProcessModes::kOffline;
            data.symbolicSampleSize = SymbolicSampleSizes::kSample32;
            data.numSamples = (int32)chunk;
            data.numInputs = (int32)in_bufs.size();
            data.inputs = in_bufs.empty() ? nullptr : in_bufs.data();
            data.numOutputs = (int32)out_bufs.size();
            data.outputs = out_bufs.data();
            data.inputParameterChanges = &input_params;
            data.outputParameterChanges = &output_params;
            data.inputEvents = &evlist;
            data.outputEvents = nullptr;
            data.processContext = &ctx;
            tresult res = processor->process(data);
            if (res != kResultOk) {
                error = "IAudioProcessor::process failed";
                return false;
            }
            // Copy output bus 0 interleaved into requested channels.
            for (uint32_t f = 0; f < chunk; f++) {
                size_t base = (frame_pos + f) * ch;
                if (ch == 2 && out0_ch >= 2) {
                    samples[base] = output_buses[0].channel_data[0][f];
                    samples[base + 1] = output_buses[0].channel_data[1][f];
                } else if (ch == 1 && out0_ch >= 2) {
                    samples[base] = 0.5f * (output_buses[0].channel_data[0][f] +
                                            output_buses[0].channel_data[1][f]);
                } else {
                    for (int32 c = 0; c < ch; c++) {
                        int32 sc = std::min<int32>(c, out0_ch - 1);
                        samples[base + c] = output_buses[0].channel_data[sc][f];
                    }
                }
            }
            frame_pos += chunk;
            project_time_samples += chunk;
        }
        return true;
    }

    bool save_state(std::vector<uint8_t>& out, std::string& error) {
        if (!component) {
            error = "no plugin loaded";
            return false;
        }
        ResizableMemoryIBStream comp_stream;
        if (component->getState(&comp_stream) != kResultOk) {
            error = "component getState failed";
            return false;
        }
        std::vector<uint8_t> comp = comp_stream.take();
        std::vector<uint8_t> ctrl;
        if (controller) {
            ResizableMemoryIBStream ctrl_stream;
            tresult res = controller->getState(&ctrl_stream);
            if (res == kResultOk) ctrl = ctrl_stream.take();
        }
        static const uint8_t magic[8] = {'K', 'S', 'S', 'V', 'S', 'T', '3', 0};
        out.clear();
        out.insert(out.end(), magic, magic + 8);
        put_u32(out, 1);
        put_u32(out, (uint32_t)comp.size());
        out.insert(out.end(), comp.begin(), comp.end());
        put_u32(out, (uint32_t)ctrl.size());
        out.insert(out.end(), ctrl.begin(), ctrl.end());
        return true;
    }

    bool load_state(const std::vector<uint8_t>& state, std::string& error) {
        if (!component) {
            error = "no plugin loaded";
            return false;
        }
        // Re-activating after state load lets async-loading plugins (sfizz)
        // pick up the new instrument on the next process call.
        deactivate();
        return apply_state(state, error);
    }

    bool set_parameter(const std::string& key, double value, std::string& error) {
        if (!controller) {
            error = "plugin has no IEditController";
            return false;
        }
        if (!std::isfinite(value) || value < 0.0 || value > 1.0) {
            error = "parameter value must be a finite normalized value in 0..=1";
            return false;
        }
        std::string digits = key;
        if (digits.rfind("param:", 0) == 0) digits = digits.substr(6);
        else if (digits.rfind("id:", 0) == 0) digits = digits.substr(3);
        else if (digits.rfind("param.", 0) == 0) digits = digits.substr(6);
        // Also allow matching a parameter's title (e.g. "Volume") case-insensitively.
        ParamID matched = (ParamID)-1;
        bool numeric = !digits.empty() &&
                       std::all_of(digits.begin(), digits.end(),
                                   [](unsigned char c) { return std::isdigit(c); });
        if (numeric) {
            matched = (ParamID)std::strtoul(digits.c_str(), nullptr, 10);
        } else {
            int32 n = controller->getParameterCount();
            for (int32 i = 0; i < n; i++) {
                ParameterInfo info{};
                if (controller->getParameterInfo(i, info) != kResultTrue) continue;
                // ParameterInfo::title is UTF-16 (String128).
                std::string title;
                for (int j = 0; j < 127 && info.title[j]; j++)
                    title.push_back((char)(info.title[j] & 0x7f));
                if (title == key) {
                    matched = info.id;
                    break;
                }
            }
        }
        if (matched == (ParamID)-1) {
            error = "unknown VST3 parameter key: " + key;
            return false;
        }
        // Check id exists in parameter info.
        bool exists = false;
        int32 n = controller->getParameterCount();
        for (int32 i = 0; i < n; i++) {
            ParameterInfo info{};
            if (controller->getParameterInfo(i, info) != kResultTrue) continue;
            if (info.id == matched) {
                exists = true;
                break;
            }
        }
        if (!exists) {
            error = "VST3 parameter id not found: " + key;
            return false;
        }
        controller->setParamNormalized(matched, value);
        pending_params[matched] = value;
        return true;
    }
};

} // namespace

int main() {
    if (const char* crash_env = std::getenv("KSS_VST3_WORKER_CRASH");
        crash_env && std::strcmp(crash_env, "1") == 0) {
        std::fprintf(stderr, "kss-vst3-worker: forced crash via KSS_VST3_WORKER_CRASH\n");
        std::fflush(stderr);
        std::abort();
    }
    std::ios::sync_with_stdio(false);
    std::unique_ptr<Plugin> plugin;

    uint32_t kind = 0;
    std::vector<uint8_t> payload;
    while (read_request(std::cin, kind, payload)) {
        std::string error;
        switch (kind) {
            case CMD_LOAD: {
                ReadCursor c{payload.data(), payload.size()};
                uint8_t format_code = 0;
                uint32_t latency_hint = 0;
                std::string id;
                std::vector<uint8_t> state;
                if (!c.u8(format_code) || !c.u32(latency_hint) || !c.str(id) || !c.bytes(state)) {
                    fail(std::cout, "malformed LOAD payload");
                    break;
                }
                if (format_code != kFormatVst3) {
                    fail(std::cout, "vst3 worker only accepts VST3 descriptors");
                    break;
                }
                (void)latency_hint;
                auto next = std::make_unique<Plugin>();
                uint32_t latency = 0;
                if (!next->load(id, state, latency, error)) {
                    fail(std::cout, error.empty() ? "VST3 load failed" : error);
                    break;
                }
                plugin = std::move(next);
                std::vector<uint8_t> body;
                put_u32(body, latency);
                write_response(std::cout, 0, body.data(), body.size());
                std::fprintf(stderr, "kss-vst3-worker: loaded %s (class=%s, latency=%u)\n",
                             plugin->path.c_str(), plugin->class_name.c_str(), latency);
                break;
            }
            case CMD_PROCESS: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                ReadCursor c{payload.data(), payload.size()};
                uint32_t sr = 0, frames = 0;
                uint16_t channels = 0;
                if (!c.u32(sr) || !c.u16(channels) || !c.u32(frames)) {
                    fail(std::cout, "malformed PROCESS header");
                    break;
                }
                uint32_t event_count = 0;
                if (!c.u32(event_count) || event_count > 1'000'000u) {
                    fail(std::cout, "malformed PROCESS events");
                    break;
                }
                std::vector<NoteEvent> events;
                events.reserve(event_count);
                bool ok = true;
                for (uint32_t i = 0; i < event_count && ok; i++) {
                    const uint8_t* p;
                    if (!c.take(4 + 3, p)) {
                        ok = false;
                        break;
                    }
                    uint32_t frame = (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
                                     ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
                    uint8_t code = p[4];
                    NoteEvent e{frame, code == 1, p[5], p[6]};
                    if (code != 1 && code != 2) ok = false;
                    events.push_back(e);
                }
                if (!ok) {
                    fail(std::cout, "malformed PROCESS event entries");
                    break;
                }
                size_t audio_bytes = 0;
                const uint8_t* audio = c.remaining(audio_bytes);
                size_t expected = (size_t)frames * channels * 4;
                if (channels == 0 || audio_bytes != expected) {
                    fail(std::cout, "audio payload size mismatch");
                    break;
                }
                std::vector<float> samples(expected / 4);
                for (size_t i = 0; i < samples.size(); i++) {
                    const uint8_t* p = audio + i * 4;
                    uint32_t bits = (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
                                    ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
                    std::memcpy(&samples[i], &bits, 4);
                }
                std::sort(events.begin(), events.end(),
                          [](const NoteEvent& a, const NoteEvent& b) { return a.frame < b.frame; });
                if (!plugin->process(sr, channels, frames, events, samples.data(), error)) {
                    fail(std::cout, error.empty() ? "VST3 process failed" : error);
                    break;
                }
                std::vector<uint8_t> body(samples.size() * 4);
                for (size_t i = 0; i < samples.size(); i++) {
                    uint32_t bits;
                    std::memcpy(&bits, &samples[i], 4);
                    for (int j = 0; j < 4; j++) body[i * 4 + j] = (uint8_t)(bits >> (8 * j));
                }
                write_response(std::cout, 0, body.data(), body.size());
                break;
            }
            case CMD_SAVE_STATE: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                std::vector<uint8_t> state;
                if (!plugin->save_state(state, error)) {
                    fail(std::cout, error.empty() ? "VST3 save_state failed" : error);
                    break;
                }
                write_response(std::cout, 0, state.data(), state.size());
                break;
            }
            case CMD_LOAD_STATE: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                ReadCursor c{payload.data(), payload.size()};
                std::vector<uint8_t> state;
                if (!c.bytes(state)) {
                    fail(std::cout, "malformed LOAD_STATE payload");
                    break;
                }
                if (!plugin->load_state(state, error)) {
                    fail(std::cout, error.empty() ? "VST3 load_state failed" : error);
                    break;
                }
                write_response(std::cout, 0, nullptr, 0);
                break;
            }
            case CMD_SET_PARAM: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                ReadCursor c{payload.data(), payload.size()};
                std::string key;
                double value = 0.0;
                if (!c.str(key) || !c.f64(value)) {
                    fail(std::cout, "malformed SET_PARAM payload");
                    break;
                }
                if (!plugin->set_parameter(key, value, error)) {
                    fail(std::cout, error.empty() ? "VST3 set_parameter failed" : error);
                    break;
                }
                write_response(std::cout, 0, nullptr, 0);
                break;
            }
            case CMD_SIMULATE_CRASH: {
                std::fprintf(stderr, "kss-vst3-worker: aborting via CMD_SIMULATE_CRASH\n");
                std::fflush(stderr);
                std::abort();
            }
            case CMD_SHUTDOWN: {
                if (plugin) plugin->shutdown();
                write_response(std::cout, 0, nullptr, 0);
                return 0;
            }
            default:
                fail(std::cout, "unknown worker command");
                break;
        }
    }
    if (plugin) plugin->shutdown();
    return 0;
}
