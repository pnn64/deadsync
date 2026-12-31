// Read DxgKrnl timestamps and emitting thread IDs for a single benchmark process.
// Compile from an x64 Developer Command Prompt with /std:c++17 /EHsc /O2.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <evntrace.h>
#include <evntcons.h>
#include <algorithm>
#include <atomic>
#include <cstring>
#include <unordered_map>
#include <cstdint>
#include <cstdio>
#include <string>
#include <thread>
#include <vector>

#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "user32.lib")

static constexpr GUID dxg = {0x802ec45a,0x1e99,0x4b83,{0x99,0x20,0x87,0xc9,0x82,0x77,0xba,0x9d}};
struct Stamp {
    long long qpc;
    DWORD tid;
    USHORT id;
    ULONGLONG key;
};
static DWORD pid;
static std::vector<Stamp> events;
static std::atomic<DWORD> presenter{0};

struct Sample {
    long long start, end;
    unsigned long long worker, window;
};
static std::vector<Sample> samples;

// Use a separate run to check whether the worker accumulates cycles while
// the game is blocked. Never translate cycle counts to microseconds.
static bool sample(HANDLE game, DWORD main_tid) {
    for (int i = 0; i < 160 && !presenter && WaitForSingleObject(game, 50) == WAIT_TIMEOUT; i++) {}
    if (!presenter || !main_tid) return false;
    auto worker = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, presenter);
    auto main = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, main_tid);
    auto timer = CreateWaitableTimerExW(nullptr, nullptr, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                                       TIMER_MODIFY_STATE | SYNCHRONIZE);
    const HANDLE handles[] = {game, timer};
    bool ok = worker && main && timer && GetProcessIdOfThread(worker) == pid && GetProcessIdOfThread(main) == pid;
    ULONGLONG deadline = GetTickCount64() + 105000;
    LARGE_INTEGER delay{};
    delay.QuadPart = -1000;
    samples.reserve(500000);
    while (ok && GetTickCount64() < deadline) {
        if (!SetWaitableTimer(timer, &delay, 0, nullptr, nullptr, FALSE)) {
            ok = false;
            break;
        }
        auto rc = WaitForMultipleObjects(2, handles, FALSE, 2000);
        if (rc == WAIT_OBJECT_0) break;
        LARGE_INTEGER a, b;
        ULONG64 wc{}, mc{};
        QueryPerformanceCounter(&a);
        ok = rc == WAIT_OBJECT_0 + 1 && QueryThreadCycleTime(worker, &wc) && QueryThreadCycleTime(main, &mc);
        QueryPerformanceCounter(&b);
        if (ok) samples.push_back({a.QuadPart, b.QuadPart, wc, mc});
    }
    if (worker) CloseHandle(worker);
    if (main) CloseHandle(main);
    if (timer) CloseHandle(timer);
    return ok && !samples.empty();
}

static void WINAPI record(EVENT_RECORD* r) {
    auto& h = r->EventHeader;
    if (h.ProcessId != pid || h.ProviderId != dxg) return;
    auto id = h.EventDescriptor.Id;
    if (id == 184 && !presenter) presenter = h.ThreadId;
    if (id == 88 || id == 90 || id == 166 || id == 184 || id == 230) {
        ULONGLONG key = 0;
        // The v0 Semaphore template begins with hAdapter, hSyncObject.
        if ((id == 88 || id == 90) && h.EventDescriptor.Version == 0) {
            unsigned width = (h.Flags & EVENT_HEADER_FLAG_32_BIT_HEADER) ? 4 : 8;
            if (r->UserDataLength >= width * 2)
                memcpy(&key, static_cast<const BYTE*>(r->UserData) + width, width);
        }
        events.push_back({h.TimeStamp.QuadPart, h.ThreadId, id, key});
    }
}

static BOOL CALLBACK window(HWND w, LPARAM data) {
    DWORD owner;
    DWORD tid = GetWindowThreadProcessId(w, &owner);
    RECT client;
    if (owner == pid && IsWindowVisible(w) && GetClientRect(w, &client) &&
            client.right > 0 && client.bottom > 0) {
        *reinterpret_cast<DWORD*>(data) = tid;
        return FALSE;
    }
    return TRUE;
}

int wmain(int argc, wchar_t** argv) {
    if ((argc != 3 && argc != 4) || !(pid = wcstoul(argv[1], nullptr, 10))) return 2;
    HANDLE game = OpenProcess(SYNCHRONIZE, FALSE, pid);
    if (!game) return 3;
    auto name = L"DeadSync-Dxg-" + std::to_wstring(pid) + L"-" + std::to_wstring(GetCurrentProcessId());
    struct {
        EVENT_TRACE_PROPERTIES p;
        wchar_t logger[1024];
    } session{};
    auto& p = session.p;
    p.Wnode.BufferSize = sizeof(session);
    p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.Wnode.ClientContext = 1;
    p.BufferSize = 128;
    p.MinimumBuffers = 96;
    p.MaximumBuffers = 256;
    p.FlushTimer = 1;
    p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    p.LoggerNameOffset = sizeof(p);
    events.reserve(1000000);
    TRACEHANDLE trace{};
    ULONG err = StartTraceW(&trace, name.c_str(), &p);
    if (err) {
        fprintf(stderr, "StartTrace %lu\n", err);
        return 4;
    }
    EVENT_TRACE_LOGFILEW input{};
    input.LoggerName = name.data();
    input.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD |
                             PROCESS_TRACE_MODE_RAW_TIMESTAMP;
    input.EventRecordCallback = record;
    TRACEHANDLE reader = OpenTraceW(&input);
    if (reader == INVALID_PROCESSTRACE_HANDLE) {
        fprintf(stderr, "OpenTrace %lu\n", GetLastError());
        ControlTraceW(trace, nullptr, &p, EVENT_TRACE_CONTROL_STOP);
        return 5;
    }
    ULONG status = 0;
    std::thread consumer([&] { status = ProcessTrace(&reader, 1, nullptr, nullptr); });
    ENABLE_TRACE_PARAMETERS params{};
    params.Version = ENABLE_TRACE_PARAMETERS_VERSION_2;
    EVENT_FILTER_DESCRIPTOR filter{reinterpret_cast<ULONGLONG>(&pid), sizeof(pid), EVENT_FILTER_TYPE_PID};
    params.FilterDescCount = 1;
    params.EnableFilterDesc = &filter;
    err = EnableTraceEx2(trace, &dxg, EVENT_CONTROL_CODE_ENABLE_PROVIDER, TRACE_LEVEL_VERBOSE,
                         0x08008001, 0, 0, &params);
    DWORD main_tid = 0;
    if (!err) {
        for (int i = 0; i < 180 && !main_tid && WaitForSingleObject(game, 50) == WAIT_TIMEOUT; i++)
            EnumWindows(window, reinterpret_cast<LPARAM>(&main_tid));
        if (argc == 4 && !sample(game, main_tid)) err = ERROR_INVALID_DATA;
        if (WaitForSingleObject(game, 110000) != WAIT_OBJECT_0) err = ERROR_TIMEOUT;
    }
    auto stopped = ControlTraceW(trace, nullptr, &p, EVENT_TRACE_CONTROL_STOP);
    if (stopped) CloseTrace(reader);
    consumer.join();
    if (!stopped) CloseTrace(reader);
    CloseHandle(game);
    fprintf(stderr, "capture=%lu reader=%lu stop=%lu lost=%lu buffersLost=%lu events=%zu window=%lu\n",
            err, status, stopped, p.EventsLost, p.RealTimeBuffersLost, events.size(), main_tid);
    if (err || status || stopped || p.EventsLost || p.RealTimeBuffersLost || !main_tid || events.empty())
        return 6;
    FILE* out = nullptr;
    if (_wfopen_s(&out, argv[2], L"wbx")) return 7;
    fprintf(out, "qpc,tid,id,window_tid,object\n");
    // Match lifetimes in time order. Do not write native handles.
    std::stable_sort(events.begin(), events.end(), [](const auto& a, const auto& b) { return a.qpc < b.qpc; });
    std::unordered_map<ULONGLONG, unsigned> live;
    unsigned seq = 0;
    for (auto& e : events) {
        if (e.key && e.id == 88) live[e.key] = ++seq;
        const unsigned tag = live.count(e.key) ? live.at(e.key) : 0;
        if (e.id == 90) live.erase(e.key);
        fprintf(out, "%lld,%lu,%u,%lu,%u\n", e.qpc, e.tid, static_cast<unsigned>(e.id), main_tid, tag);
    }
    if (fclose(out)) return 8;
    if (argc == 4) {
        if (_wfopen_s(&out, argv[3], L"wbx")) return 9;
        fprintf(out, "start,end,worker,window,tid\n");
        for (auto& s : samples)
            fprintf(out, "%lld,%lld,%llu,%llu,%lu\n", s.start, s.end, s.worker, s.window, presenter.load());
        if (fclose(out)) return 10;
    }
    return 0;
}
