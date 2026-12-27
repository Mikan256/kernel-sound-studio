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
//   8 LIST_PARAMS:    empty -> params[]
//   9 GET_PARAM_STRING: u32 param_id -> str
//  10 LIST_PROGRAMS:  empty -> units[], program lists[]
//  11 SELECT_PROGRAM: u32 list_id, i32 program_index -> empty
//  12 SET_BYPASS:     u8 bypass -> empty
//  13 LIST_BUSES:     empty -> inputs[], outputs[]
//  14 OPEN_EDITOR:    empty -> u64 x11_window_id
//  15 CLOSE_EDITOR:   empty -> empty
//
// OPEN_EDITOR creates an X11 top-level window (title "<plugin> - KSS VST3
// Editor") and a child XEmbed parent, calls IEditController::createView(kEditor),
// IPlugView::setFrame(IPlugFrame*) and attached(X11EmbedWindowID). The X11 event
// loop runs on a separate thread so the stdio protocol loop stays responsive.
// Requires DISPLAY and X11; errors are returned as explicit error responses.
//
// State blob written by SAVE_STATE:
//   "KSSVST3\0" u32 version(=1), u32 comp_len comp, u32 ctrl_len ctrl
// LOAD/LOAD_STATE also accepts a raw VST3 component state (e.g. a .vststate
// file or the sfizz v6 session state) for interoperability.
//
// Multiple output buses: all output buses are processed and summed down into
// the host's mono/stereo protocol output (stereo: bus ch0->L, ch1->R, mono bus
// duplicated; mono: average of each bus's channels; channels >2 ignored).
//
// Env KSS_VST3_WORKER_CRASH=1 makes the worker abort at startup (test only).
#if defined(_WIN32)
#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef _CRT_SECURE_NO_WARNINGS
#define _CRT_SECURE_NO_WARNINGS
#endif
#endif
#include <algorithm>
#include <cctype>
#include <iostream>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <chrono>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#if !defined(_WIN32)
#include <poll.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/Xatom.h>
#endif

#include "pluginterfaces/base/funknownimpl.h"
#include "pluginterfaces/base/ibstream.h"
#include "pluginterfaces/gui/iplugview.h"
#include "pluginterfaces/vst/ivstaudioprocessor.h"
#include "pluginterfaces/vst/ivstcomponent.h"
#include "pluginterfaces/vst/ivsteditcontroller.h"
#include "pluginterfaces/vst/ivstevents.h"
#include "pluginterfaces/vst/ivstparameterchanges.h"
#include "pluginterfaces/vst/ivstunits.h"
#include "pluginterfaces/vst/vstspeaker.h"
#include "public.sdk/source/vst/hosting/hostclasses.h"
#include "public.sdk/source/vst/hosting/module.h"
#include "public.sdk/source/vst/hosting/eventlist.h"
#include "public.sdk/source/vst/hosting/parameterchanges.h"
#include "public.sdk/source/vst/hosting/plugprovider.h"
#include "public.sdk/source/vst/utility/memoryibstream.h"
#include "public.sdk/source/vst/utility/stringconvert.h"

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
constexpr uint32_t CMD_LIST_PARAMS = 8;
constexpr uint32_t CMD_GET_PARAM_STRING = 9;
constexpr uint32_t CMD_LIST_PROGRAMS = 10;
constexpr uint32_t CMD_SELECT_PROGRAM = 11;
constexpr uint32_t CMD_SET_BYPASS = 12;
constexpr uint32_t CMD_LIST_BUSES = 13;
constexpr uint32_t CMD_OPEN_EDITOR = 14;
constexpr uint32_t CMD_CLOSE_EDITOR = 15;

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
    bool i32(int32_t& v) {
        uint32_t raw = 0;
        if (!u32(raw)) return false;
        v = (int32_t)raw;
        return true;
    }
    bool u64(uint64_t& v) {
        const uint8_t* p;
        if (!take(8, p)) return false;
        v = 0;
        for (int i = 0; i < 8; i++) v |= (uint64_t)p[i] << (8 * i);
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

void put_u16(std::vector<uint8_t>& b, uint16_t v) {
    for (int i = 0; i < 2; i++) b.push_back((uint8_t)(v >> (8 * i)));
}

void put_u32(std::vector<uint8_t>& b, uint32_t v) {
    for (int i = 0; i < 4; i++) b.push_back((uint8_t)(v >> (8 * i)));
}

void put_u64(std::vector<uint8_t>& b, uint64_t v) {
    for (int i = 0; i < 8; i++) b.push_back((uint8_t)(v >> (8 * i)));
}

void put_f64(std::vector<uint8_t>& b, double v) {
    uint64_t bits = 0;
    std::memcpy(&bits, &v, 8);
    put_u64(b, bits);
}

void put_str(std::vector<uint8_t>& b, const std::string& s) {
    size_t n = std::min<size_t>(s.size(), 65535u);
    put_u16(b, (uint16_t)n);
    b.insert(b.end(), s.begin(), s.begin() + (std::ptrdiff_t)n);
}

void put_i32(std::vector<uint8_t>& b, int32_t v) {
    put_u32(b, (uint32_t)v);
}

std::string utf16_to_utf8(const String128 s) {
    return Steinberg::Vst::StringConvert::convert(static_cast<const TChar*>(s));
}

std::string to_lower_ascii(std::string s) {
    std::transform(s.begin(), s.end(), s.begin(),
                   [](unsigned char c) { return (char)std::tolower(c); });
    return s;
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

// Minimal IComponentHandler/IComponentHandler2/IUnitHandler/IUnitHandler2 implementation.
struct ComponentHandler
    : U::Implements<U::Directly<IComponentHandler, IComponentHandler2, IUnitHandler, IUnitHandler2>> {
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
    tresult PLUGIN_API notifyUnitSelection(UnitID) override { return kResultOk; }
    tresult PLUGIN_API notifyProgramListChange(ProgramListID, int32) override { return kResultOk; }
    tresult PLUGIN_API notifyUnitByBusChange() override { return kResultOk; }
};

#if !defined(_WIN32)

struct Editor;

// Minimal Linux IRunLoop backed by the editor event thread.
struct EditorRunLoop : U::ImplementsNonDestroyable<U::Directly<Linux::IRunLoop>> {
    struct TimerEntry {
        Linux::ITimerHandler* handler = nullptr;
        Linux::TimerInterval interval_ms = 16;
        uint64_t next_ms = 0;
    };
    std::mutex mutex;
    std::map<Linux::FileDescriptor, Linux::IEventHandler*> handlers;
    std::map<uint64_t, TimerEntry> timers;
    uint64_t next_timer_id = 1;

    static uint64_t now_ms() {
        using namespace std::chrono;
        return (uint64_t)duration_cast<milliseconds>(steady_clock::now().time_since_epoch())
            .count();
    }

    tresult PLUGIN_API registerEventHandler(Linux::IEventHandler* handler,
                                            Linux::FileDescriptor fd) override {
        if (!handler || fd < 0) return kInvalidArgument;
        std::lock_guard<std::mutex> lock(mutex);
        if (handlers.find(fd) != handlers.end()) return kInvalidArgument;
        handler->addRef();
        handlers[fd] = handler;
        return kResultOk;
    }

    tresult PLUGIN_API unregisterEventHandler(Linux::IEventHandler* handler) override {
        if (!handler) return kInvalidArgument;
        Linux::IEventHandler* removed = nullptr;
        {
            std::lock_guard<std::mutex> lock(mutex);
            for (auto it = handlers.begin(); it != handlers.end(); ++it) {
                if (it->second == handler) {
                    removed = it->second;
                    handlers.erase(it);
                    break;
                }
            }
        }
        if (!removed) return kResultFalse;
        removed->release();
        return kResultOk;
    }

    tresult PLUGIN_API registerTimer(Linux::ITimerHandler* handler,
                                     Linux::TimerInterval milliseconds) override {
        if (!handler || milliseconds == 0) return kInvalidArgument;
        std::lock_guard<std::mutex> lock(mutex);
        handler->addRef();
        TimerEntry entry;
        entry.handler = handler;
        entry.interval_ms = milliseconds;
        entry.next_ms = now_ms() + milliseconds;
        timers[next_timer_id++] = entry;
        return kResultOk;
    }

    tresult PLUGIN_API unregisterTimer(Linux::ITimerHandler* handler) override {
        if (!handler) return kInvalidArgument;
        Linux::ITimerHandler* removed = nullptr;
        {
            std::lock_guard<std::mutex> lock(mutex);
            for (auto it = timers.begin(); it != timers.end(); ++it) {
                if (it->second.handler == handler) {
                    removed = it->second.handler;
                    timers.erase(it);
                    break;
                }
            }
        }
        if (!removed) return kResultFalse;
        removed->release();
        return kResultOk;
    }

    void collect_fds(std::vector<std::pair<int, Linux::IEventHandler*>>& out) {
        std::lock_guard<std::mutex> lock(mutex);
        out.clear();
        for (auto& kv : handlers) {
            kv.second->addRef();
            out.emplace_back(kv.first, kv.second);
        }
    }

    void collect_due_timers(uint64_t now, std::vector<Linux::ITimerHandler*>& out) {
        std::lock_guard<std::mutex> lock(mutex);
        out.clear();
        for (auto& kv : timers) {
            if (kv.second.next_ms <= now) {
                kv.second.next_ms = now + kv.second.interval_ms;
                kv.second.handler->addRef();
                out.push_back(kv.second.handler);
            }
        }
    }
};

struct EditorFrame : U::ImplementsNonDestroyable<U::Directly<IPlugFrame>> {
    Editor* editor = nullptr;
    tresult PLUGIN_API resizeView(IPlugView* view, ViewRect* newSize) override;
    tresult PLUGIN_API queryInterface(const TUID iid, void** obj) override;
};

struct Editor {
    Display* display = nullptr;
    Window window = 0;
    Window embed_parent = 0;
    Window plug_window = 0;
    IPlugView* view = nullptr;
    EditorFrame frame;
    EditorRunLoop runloop;
    std::thread thread;
    std::atomic<bool> running{false};
    std::atomic<bool> in_resize{false};
    std::mutex mutex;
    int width = 0;
    int height = 0;
    Atom xembed_atom = None;
    std::string title;

    Editor() { frame.editor = this; }
    ~Editor() { close(); }

    bool is_open() const { return display != nullptr || view != nullptr; }

    void release_view_and_windows() {
        if (view) {
            view->setFrame(nullptr);
            view->removed();
            view->release();
            view = nullptr;
        }
        if (display) {
            if (embed_parent) {
                XDestroyWindow(display, embed_parent);
                embed_parent = 0;
            }
            if (window) {
                XDestroyWindow(display, window);
                window = 0;
            }
            XSync(display, False);
            XCloseDisplay(display);
            display = nullptr;
        }
        plug_window = 0;
        xembed_atom = None;
    }

    void send_xembed(Window target, long message, long detail, long data1, long data2) {
        if (!display || !target || xembed_atom == None) return;
        XEvent ev{};
        ev.xclient.type = ClientMessage;
        ev.xclient.window = target;
        ev.xclient.message_type = xembed_atom;
        ev.xclient.format = 32;
        ev.xclient.data.l[0] = CurrentTime;
        ev.xclient.data.l[1] = message;
        ev.xclient.data.l[2] = detail;
        ev.xclient.data.l[3] = data1;
        ev.xclient.data.l[4] = data2;
        XSendEvent(display, target, False, NoEventMask, &ev);
        XFlush(display);
    }

    void handle_x_event(const XEvent& ev) {
        switch (ev.type) {
            case CreateNotify:
                if (ev.xcreatewindow.parent == embed_parent) {
                    plug_window = ev.xcreatewindow.window;
                    XResizeWindow(display, plug_window, (unsigned)width, (unsigned)height);
                    XMapWindow(display, plug_window);
                    // XEMBED_EMBEDDED_NOTIFY (0), version 0
                    send_xembed(plug_window, 0, 0, (long)embed_parent, 0);
                    XFlush(display);
                }
                break;
            case ConfigureNotify:
                if (ev.xconfigure.window == window) {
                    int w = ev.xconfigure.width;
                    int h = ev.xconfigure.height;
                    if (w > 0 && h > 0 && (w != width || h != height)) {
                        width = w;
                        height = h;
                        if (embed_parent)
                            XResizeWindow(display, embed_parent, (unsigned)w, (unsigned)h);
                        if (plug_window)
                            XResizeWindow(display, plug_window, (unsigned)w, (unsigned)h);
                        XFlush(display);
                    }
                }
                break;
            case Expose:
                if (ev.xexpose.window == window && ev.xexpose.count == 0) {
                    XClearWindow(display, window);
                    XFlush(display);
                }
                break;
            case DestroyNotify:
                if (ev.xdestroywindow.window == plug_window) plug_window = 0;
                break;
            default:
                break;
        }
    }

    void event_loop() {
        while (running.load()) {
            {
                std::lock_guard<std::mutex> lock(mutex);
                if (display) {
                    while (XPending(display) > 0) {
                        XEvent ev;
                        XNextEvent(display, &ev);
                        handle_x_event(ev);
                    }
                }
            }
            std::vector<std::pair<int, Linux::IEventHandler*>> handles;
            runloop.collect_fds(handles);
            std::vector<struct pollfd> pfds;
            pfds.reserve(handles.size());
            for (auto& h : handles) {
                struct pollfd pfd{};
                pfd.fd = h.first;
                pfd.events = POLLIN;
                pfds.push_back(pfd);
            }
            int ready = poll(pfds.empty() ? nullptr : pfds.data(), pfds.size(), 10);
            if (ready > 0) {
                for (size_t i = 0; i < pfds.size(); i++) {
                    if (pfds[i].revents & (POLLIN | POLLERR | POLLHUP))
                        handles[i].second->onFDIsSet(handles[i].first);
                }
            }
            for (auto& h : handles) h.second->release();
            std::vector<Linux::ITimerHandler*> due;
            runloop.collect_due_timers(EditorRunLoop::now_ms(), due);
            for (auto* t : due) {
                t->onTimer();
                t->release();
            }
            if (ready < 0) std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
    }

    bool open(IEditController* controller, const std::string& plugin_name, uint64_t& window_id,
              std::string& error) {
        if (is_open()) {
            error = "editor is already open";
            return false;
        }
        const char* display_env = std::getenv("DISPLAY");
        if (!display_env || !*display_env) {
            error = "cannot open editor: DISPLAY is not set (X11 display is required)";
            return false;
        }
        static std::once_flag x11_init_once;
        std::call_once(x11_init_once, []() { XInitThreads(); });
        display = XOpenDisplay(nullptr);
        if (!display) {
            error = std::string("cannot open editor: XOpenDisplay failed (DISPLAY=") +
                    display_env + ")";
            return false;
        }
        if (!controller) {
            error = "cannot open editor: plugin has no IEditController";
            release_view_and_windows();
            return false;
        }
        view = controller->createView(ViewType::kEditor);
        if (!view) {
            error = "plugin does not provide an editor view (createView(kEditor) returned null)";
            release_view_and_windows();
            return false;
        }
        if (view->isPlatformTypeSupported(kPlatformTypeX11EmbedWindowID) != kResultTrue) {
            error = "plugin editor does not support X11EmbedWindowID";
            release_view_and_windows();
            return false;
        }
        ViewRect rect{};
        if (view->getSize(&rect) != kResultTrue) {
            error = "plugin editor did not report a view size";
            release_view_and_windows();
            return false;
        }
        width = rect.right - rect.left;
        height = rect.bottom - rect.top;
        if (width <= 0) width = 480;
        if (height <= 0) height = 320;
        if (width < 80) width = 80;
        if (height < 60) height = 60;

        int screen = DefaultScreen(display);
        Window root = RootWindow(display, screen);
        window = XCreateSimpleWindow(display, root, 60, 60, (unsigned)width,
                                     (unsigned)height, 1, BlackPixel(display, screen),
                                     WhitePixel(display, screen));
        if (!window) {
            error = "cannot open editor: XCreateSimpleWindow failed";
            release_view_and_windows();
            return false;
        }
        title = (plugin_name.empty() ? std::string("VST3 Plugin") : plugin_name) +
                " - KSS VST3 Editor";
        XStoreName(display, window, title.c_str());
        Atom wm_delete = XInternAtom(display, "WM_DELETE_WINDOW", False);
        XSetWMProtocols(display, window, &wm_delete, 1);
        XSelectInput(display, window, ExposureMask | StructureNotifyMask | FocusChangeMask);
        XMapWindow(display, window);

        XSetWindowAttributes attrs{};
        attrs.override_redirect = True;
        attrs.background_pixel = WhitePixel(display, screen);
        unsigned long mask = CWOverrideRedirect | CWBackPixel;
        embed_parent = XCreateWindow(display, window, 0, 0, (unsigned)width,
                                     (unsigned)height, 0, CopyFromParent, InputOutput,
                                     CopyFromParent, mask, &attrs);
        if (!embed_parent) {
            error = "cannot open editor: failed to create X11 embed parent window";
            release_view_and_windows();
            return false;
        }
        XSelectInput(display, embed_parent,
                     SubstructureNotifyMask | PropertyChangeMask | ExposureMask |
                         StructureNotifyMask);
        xembed_atom = XInternAtom(display, "_XEMBED", True);
        XMapWindow(display, embed_parent);
        XFlush(display);

        view->setFrame(&frame);
        tresult attached = view->attached(reinterpret_cast<void*>((uintptr_t)embed_parent),
                                          kPlatformTypeX11EmbedWindowID);
        if (attached != kResultTrue) {
            error = "plugin editor failed to attach (IPlugView::attached X11EmbedWindowID)";
            release_view_and_windows();
            return false;
        }
        XFlush(display);
        running.store(true);
        thread = std::thread([this]() { event_loop(); });
        window_id = (uint64_t)window;
        return true;
    }

    bool close() {
        bool was_open = is_open();
        if (thread.joinable()) {
            running.store(false);
            thread.join();
        }
        std::lock_guard<std::mutex> lock(mutex);
        if (view || display) {
            release_view_and_windows();
        }
        return was_open;
    }

    tresult resize_view(IPlugView* v, ViewRect* newSize) {
        if (!newSize) return kInvalidArgument;
        if (in_resize.exchange(true)) return kResultOk;
        int w = std::max(1, newSize->right - newSize->left);
        int h = std::max(1, newSize->bottom - newSize->top);
        {
            std::lock_guard<std::mutex> lock(mutex);
            width = w;
            height = h;
            if (display && window) {
                XResizeWindow(display, window, (unsigned)w, (unsigned)h);
                if (embed_parent)
                    XResizeWindow(display, embed_parent, (unsigned)w, (unsigned)h);
                if (plug_window)
                    XResizeWindow(display, plug_window, (unsigned)w, (unsigned)h);
                XFlush(display);
            }
        }
        tresult res = kResultOk;
        if (v) res = v->onSize(newSize);
        in_resize.store(false);
        return res;
    }
};

tresult PLUGIN_API EditorFrame::resizeView(IPlugView* view, ViewRect* newSize) {
    if (!editor) return kInvalidArgument;
    return editor->resize_view(view, newSize);
}

tresult PLUGIN_API EditorFrame::queryInterface(const TUID iid, void** obj) {
    if (!obj) return kInvalidArgument;
    if (FUnknownPrivate::iidEqual(iid, IPlugFrame::iid) ||
        FUnknownPrivate::iidEqual(iid, FUnknown::iid)) {
        *obj = static_cast<IPlugFrame*>(this);
        return kResultOk;
    }
    if (editor && FUnknownPrivate::iidEqual(iid, Linux::IRunLoop::iid)) {
        *obj = static_cast<Linux::IRunLoop*>(&editor->runloop);
        return kResultOk;
    }
    *obj = nullptr;
    return kNoInterface;
}

#else // _WIN32

// Windows audio-only build: IPlugView X11 embedding is not implemented yet.
// OPEN_EDITOR returns an explicit error and the audio worker functions
// normally without X11 headers or libraries.
struct Editor {
    bool open(IEditController*, const std::string&, uint64_t&, std::string& error) {
        error = "GUI editor (IPlugView X11 embedding) is not supported on Windows in this build";
        return false;
    }
    bool close() { return false; }
};

#endif // !_WIN32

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
    Editor editor;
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
        editor.close();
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
            // Sum all output buses down into the requested mono/stereo channels.
            for (uint32_t f = 0; f < chunk; f++) {
                size_t base = (frame_pos + f) * ch;
                float left = 0.0f;
                float right = 0.0f;
                float mono = 0.0f;
                for (const auto& bus : output_buses) {
                    const int32 nb = bus.channels;
                    if (nb <= 0) continue;
                    if (ch == 2) {
                        left += bus.channel_data[0][f];
                        if (nb >= 2)
                            right += bus.channel_data[1][f];
                        else
                            right += bus.channel_data[0][f];
                    } else {
                        float sum = 0.0f;
                        for (int32 c = 0; c < nb; c++) sum += bus.channel_data[c][f];
                        mono += sum / (float)nb;
                    }
                }
                if (ch == 2) {
                    samples[base] = left;
                    samples[base + 1] = right;
                } else {
                    samples[base] = mono;
                }
            }
            frame_pos += chunk;
            project_time_samples += chunk;
        }
        return true;
    }

    bool resolve_param_key(const std::string& key, ParamID& matched, std::string& error) {
        if (!controller) {
            error = "plugin has no IEditController";
            return false;
        }
        std::string digits = key;
        if (digits.rfind("param:", 0) == 0) digits = digits.substr(6);
        else if (digits.rfind("id:", 0) == 0) digits = digits.substr(3);
        else if (digits.rfind("param.", 0) == 0) digits = digits.substr(6);
        bool numeric = !digits.empty() &&
                       std::all_of(digits.begin(), digits.end(),
                                   [](unsigned char c) { return std::isdigit(c); });
        int32 n = controller->getParameterCount();
        if (numeric) {
            ParamID candidate = (ParamID)std::strtoul(digits.c_str(), nullptr, 10);
            for (int32 i = 0; i < n; i++) {
                ParameterInfo info{};
                if (controller->getParameterInfo(i, info) == kResultTrue && info.id == candidate) {
                    matched = candidate;
                    return true;
                }
            }
            error = "VST3 parameter id not found: " + key;
            return false;
        }
        const std::string wanted = to_lower_ascii(key);
        for (int32 i = 0; i < n; i++) {
            ParameterInfo info{};
            if (controller->getParameterInfo(i, info) != kResultTrue) continue;
            std::string title = to_lower_ascii(utf16_to_utf8(info.title));
            std::string short_title = to_lower_ascii(utf16_to_utf8(info.shortTitle));
            if (title == wanted || (!short_title.empty() && short_title == wanted)) {
                matched = info.id;
                return true;
            }
        }
        error = "unknown VST3 parameter key: " + key;
        return false;
    }

    bool get_param_info_by_id(ParamID id, ParameterInfo& out) {
        if (!controller) return false;
        int32 n = controller->getParameterCount();
        for (int32 i = 0; i < n; i++) {
            ParameterInfo info{};
            if (controller->getParameterInfo(i, info) == kResultTrue && info.id == id) {
                out = info;
                return true;
            }
        }
        return false;
    }

    bool list_parameters(std::vector<uint8_t>& body, std::string& error) {
        if (!controller) {
            error = "plugin has no IEditController";
            return false;
        }
        int32 count = controller->getParameterCount();
        if (count < 0) {
            error = "getParameterCount returned a negative value";
            return false;
        }
        put_u32(body, (uint32_t)count);
        for (int32 i = 0; i < count; i++) {
            ParameterInfo info{};
            if (controller->getParameterInfo(i, info) != kResultOk) {
                error = "getParameterInfo failed at index " + std::to_string(i);
                return false;
            }
            put_u32(body, (uint32_t)info.id);
            put_str(body, utf16_to_utf8(info.title));
            put_str(body, utf16_to_utf8(info.shortTitle));
            put_str(body, utf16_to_utf8(info.units));
            put_i32(body, info.stepCount);
            put_f64(body, info.defaultNormalizedValue);
            put_f64(body, controller->getParamNormalized(info.id));
            put_u32(body, (uint32_t)info.flags);
        }
        return true;
    }

    bool get_param_string(uint32_t param_id, std::string& out, std::string& error) {
        if (!controller) {
            error = "plugin has no IEditController";
            return false;
        }
        ParameterInfo info{};
        if (!get_param_info_by_id((ParamID)param_id, info)) {
            error = "VST3 parameter id not found: " + std::to_string(param_id);
            return false;
        }
        String128 text{};
        ParamValue value = controller->getParamNormalized(info.id);
        tresult res = controller->getParamStringByValue(info.id, value, text);
        if (res != kResultOk) {
            error = "getParamStringByValue failed for parameter " + std::to_string(param_id);
            return false;
        }
        out = utf16_to_utf8(text);
        return true;
    }

    bool list_programs(std::vector<uint8_t>& body, std::string& error) {
        if (!controller) {
            error = "plugin has no IEditController";
            return false;
        }
        IPtr<IUnitInfo> unit_info = U::cast<IUnitInfo>(controller);
        if (!unit_info) {
            put_u32(body, 0);
            put_u32(body, 0);
            return true;
        }
        int32 unit_count = unit_info->getUnitCount();
        if (unit_count < 0) {
            error = "getUnitCount returned a negative value";
            return false;
        }
        put_u32(body, (uint32_t)unit_count);
        for (int32 i = 0; i < unit_count; i++) {
            UnitInfo unit{};
            if (unit_info->getUnitInfo(i, unit) != kResultOk) {
                error = "getUnitInfo failed at index " + std::to_string(i);
                return false;
            }
            put_i32(body, (int32_t)unit.id);
            put_i32(body, (int32_t)unit.parentUnitId);
            put_str(body, utf16_to_utf8(unit.name));
            put_i32(body, (int32_t)unit.programListId);
        }
        int32 list_count = unit_info->getProgramListCount();
        if (list_count < 0) {
            error = "getProgramListCount returned a negative value";
            return false;
        }
        put_u32(body, (uint32_t)list_count);
        for (int32 i = 0; i < list_count; i++) {
            ProgramListInfo list{};
            if (unit_info->getProgramListInfo(i, list) != kResultOk) {
                error = "getProgramListInfo failed at index " + std::to_string(i);
                return false;
            }
            put_i32(body, (int32_t)list.id);
            put_str(body, utf16_to_utf8(list.name));
            int32 program_count = list.programCount > 0 ? list.programCount : 0;
            put_u32(body, (uint32_t)program_count);
            for (int32 j = 0; j < program_count; j++) {
                String128 name{};
                if (unit_info->getProgramName(list.id, j, name) != kResultOk)
                    name[0] = 0;
                put_i32(body, j);
                put_str(body, utf16_to_utf8(name));
            }
        }
        return true;
    }

    bool select_program(int32_t list_id, int32_t program_index, std::string& error) {
        if (!controller) {
            error = "plugin has no IEditController";
            return false;
        }
        IPtr<IUnitInfo> unit_info = U::cast<IUnitInfo>(controller);
        if (!unit_info) {
            error = "plugin does not expose IUnitInfo program support";
            return false;
        }
        int32 list_count = unit_info->getProgramListCount();
        if (list_count <= 0) {
            error = "plugin exposes no program list";
            return false;
        }
        ProgramListInfo target{};
        bool found_list = false;
        for (int32 i = 0; i < list_count; i++) {
            ProgramListInfo list{};
            if (unit_info->getProgramListInfo(i, list) != kResultOk) continue;
            if (list.id == list_id) {
                target = list;
                found_list = true;
                break;
            }
        }
        if (!found_list) {
            error = "program list id not found: " + std::to_string(list_id);
            return false;
        }
        if (program_index < 0 || program_index >= target.programCount) {
            error = "program index out of range: " + std::to_string(program_index) +
                    " (count=" + std::to_string(target.programCount) + ")";
            return false;
        }
        // Find the unit using this list (if any), then its program change parameter.
        UnitID target_unit = kRootUnitId;
        int32 unit_count = unit_info->getUnitCount();
        for (int32 i = 0; i < unit_count; i++) {
            UnitInfo unit{};
            if (unit_info->getUnitInfo(i, unit) == kResultOk && unit.programListId == list_id) {
                target_unit = unit.id;
                break;
            }
        }
        ParamID program_param = kNoParamId;
        int32 n = controller->getParameterCount();
        for (int pass = 0; pass < 2 && program_param == kNoParamId; pass++) {
            for (int32 i = 0; i < n; i++) {
                ParameterInfo info{};
                if (controller->getParameterInfo(i, info) != kResultOk) continue;
                if ((info.flags & ParameterInfo::kIsProgramChange) == 0) continue;
                if (pass == 0 && info.unitId != target_unit) continue;
                program_param = info.id;
                break;
            }
        }
        if (program_param == kNoParamId) {
            error = "plugin exposes program list but no program change parameter";
            return false;
        }
        double normalized =
            target.programCount <= 1 ? 0.0 : (double)program_index / (double)(target.programCount - 1);
        if (normalized < 0.0) normalized = 0.0;
        if (normalized > 1.0) normalized = 1.0;
        controller->setParamNormalized(program_param, normalized);
        pending_params[program_param] = normalized;
        return true;
    }

    bool set_bypass(bool bypass, std::string& error) {
        if (!controller) {
            error = "plugin has no IEditController";
            return false;
        }
        ParamID bypass_param = kNoParamId;
        int32 n = controller->getParameterCount();
        for (int32 i = 0; i < n; i++) {
            ParameterInfo info{};
            if (controller->getParameterInfo(i, info) != kResultOk) continue;
            if ((info.flags & ParameterInfo::kIsBypass) != 0) {
                bypass_param = info.id;
                break;
            }
        }
        if (bypass_param == kNoParamId) {
            error = "plugin does not expose a VST3 bypass parameter";
            return false;
        }
        double normalized = bypass ? 1.0 : 0.0;
        controller->setParamNormalized(bypass_param, normalized);
        pending_params[bypass_param] = normalized;
        return true;
    }

    bool list_buses(std::vector<uint8_t>& body, std::string& error) {
        if (!component) {
            error = "no plugin loaded";
            return false;
        }
        auto write_dir = [&](BusDirection dir) -> bool {
            int32 count = component->getBusCount(MediaTypes::kAudio, dir);
            if (count < 0) {
                error = "getBusCount returned a negative value";
                return false;
            }
            put_u32(body, (uint32_t)count);
            for (int32 i = 0; i < count; i++) {
                BusInfo info{};
                if (component->getBusInfo(MediaTypes::kAudio, dir, i, info) != kResultOk) {
                    error = "getBusInfo failed at index " + std::to_string(i);
                    return false;
                }
                put_u32(body, (uint32_t)i);
                put_str(body, utf16_to_utf8(info.name));
                put_u32(body, (uint32_t)(info.channelCount > 0 ? info.channelCount : 0));
                put_u32(body, (uint32_t)info.busType);
                put_u32(body, (uint32_t)info.flags);
                SpeakerArrangement arrangement = 0;
                if (processor &&
                    processor->getBusArrangement(dir, i, arrangement) != kResultOk) {
                    if (info.channelCount == 1)
                        arrangement = SpeakerArr::kMono;
                    else if (info.channelCount == 2)
                        arrangement = SpeakerArr::kStereo;
                    else
                        arrangement = 0;
                }
                put_u64(body, (uint64_t)arrangement);
            }
            return true;
        };
        if (!write_dir(BusDirections::kInput)) return false;
        if (!write_dir(BusDirections::kOutput)) return false;
        return true;
    }

    bool open_editor(uint64_t& window_id, std::string& error) {
        if (!component || !controller) {
            error = "cannot open editor: plugin has no IEditController";
            return false;
        }
        return editor.open(controller, class_name, window_id, error);
    }

    bool close_editor(std::string& error) {
        if (!editor.close()) {
            error = "editor is not open";
            return false;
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
        ParamID matched = kNoParamId;
        if (!resolve_param_key(key, matched, error)) return false;
        controller->setParamNormalized(matched, value);
        pending_params[matched] = value;
        return true;
    }
};

} // namespace

int main(int argc, char** argv) {
    if (argc > 1 && (std::strcmp(argv[1], "--help") == 0 || std::strcmp(argv[1], "-h") == 0)) {
        std::printf(
            "kss-vst3-worker: KSS VST3 hosting worker (framed binary protocol on stdio)\n"
            "Commands: LOAD/PROCESS/SAVE_STATE/LOAD_STATE/SET_PARAM/SET_BYPASS/\n"
            "  LIST_PARAMS/GET_PARAM_STRING/LIST_PROGRAMS/SELECT_PROGRAM/LIST_BUSES/\n"
            "  OPEN_EDITOR/CLOSE_EDITOR/SIMULATE_CRASH/SHUTDOWN\n"
            "Editor requires X11 (DISPLAY) and X11EmbedWindowID on Linux/XWayland.\n");
        return 0;
    }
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
            case CMD_LIST_PARAMS: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                std::vector<uint8_t> body;
                if (!plugin->list_parameters(body, error)) {
                    fail(std::cout, error.empty() ? "VST3 list_parameters failed" : error);
                    break;
                }
                write_response(std::cout, 0, body.data(), body.size());
                break;
            }
            case CMD_GET_PARAM_STRING: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                ReadCursor c{payload.data(), payload.size()};
                uint32_t param_id = 0;
                if (!c.u32(param_id)) {
                    fail(std::cout, "malformed GET_PARAM_STRING payload");
                    break;
                }
                std::string text;
                if (!plugin->get_param_string(param_id, text, error)) {
                    fail(std::cout, error.empty() ? "VST3 get_param_string failed" : error);
                    break;
                }
                std::vector<uint8_t> body;
                put_str(body, text);
                write_response(std::cout, 0, body.data(), body.size());
                break;
            }
            case CMD_LIST_PROGRAMS: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                std::vector<uint8_t> body;
                if (!plugin->list_programs(body, error)) {
                    fail(std::cout, error.empty() ? "VST3 list_programs failed" : error);
                    break;
                }
                write_response(std::cout, 0, body.data(), body.size());
                break;
            }
            case CMD_SELECT_PROGRAM: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                ReadCursor c{payload.data(), payload.size()};
                int32_t list_id = 0, program_index = 0;
                if (!c.i32(list_id) || !c.i32(program_index)) {
                    fail(std::cout, "malformed SELECT_PROGRAM payload");
                    break;
                }
                if (!plugin->select_program(list_id, program_index, error)) {
                    fail(std::cout, error.empty() ? "VST3 select_program failed" : error);
                    break;
                }
                write_response(std::cout, 0, nullptr, 0);
                break;
            }
            case CMD_SET_BYPASS: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                ReadCursor c{payload.data(), payload.size()};
                uint8_t bypass = 0;
                if (!c.u8(bypass)) {
                    fail(std::cout, "malformed SET_BYPASS payload");
                    break;
                }
                if (!plugin->set_bypass(bypass != 0, error)) {
                    fail(std::cout, error.empty() ? "VST3 set_bypass failed" : error);
                    break;
                }
                write_response(std::cout, 0, nullptr, 0);
                break;
            }
            case CMD_LIST_BUSES: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                std::vector<uint8_t> body;
                if (!plugin->list_buses(body, error)) {
                    fail(std::cout, error.empty() ? "VST3 list_buses failed" : error);
                    break;
                }
                write_response(std::cout, 0, body.data(), body.size());
                break;
            }
            case CMD_OPEN_EDITOR: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                uint64_t window_id = 0;
                if (!plugin->open_editor(window_id, error)) {
                    fail(std::cout, error.empty() ? "VST3 open_editor failed" : error);
                    break;
                }
                std::vector<uint8_t> body;
                put_u64(body, window_id);
                write_response(std::cout, 0, body.data(), body.size());
                break;
            }
            case CMD_CLOSE_EDITOR: {
                if (!plugin) {
                    fail(std::cout, "plugin is not loaded");
                    break;
                }
                if (!plugin->close_editor(error)) {
                    fail(std::cout, error.empty() ? "VST3 close_editor failed" : error);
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
