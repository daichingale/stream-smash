// WASAPI process-tree loopback. Stdout is raw PCM; never fall back to a device mix.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <audioclientactivationparams.h>
#include <propidl.h>
#include <wrl.h>
#include <array>
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <cstdint>
#include <limits>

using Microsoft::WRL::ComPtr;
using Microsoft::WRL::RuntimeClass;
using Microsoft::WRL::RuntimeClassFlags;
using Microsoft::WRL::ClassicCom;
using Microsoft::WRL::FtmBase;

namespace {
constexpr DWORD rate = 44100;
constexpr DWORD align = 4;
constexpr DWORD chunk = (rate / 100) * align;
using Clock = std::chrono::steady_clock;
using namespace std::chrono_literals;

struct Handle {
    HANDLE value = nullptr;
    explicit Handle(HANDLE h) : value(h) {}
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    ~Handle() { if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value); }
};
struct ComScope {
    HRESULT result = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    ~ComScope() { if (SUCCEEDED(result)) CoUninitialize(); }
};

int failure(const char* where, HRESULT hr) {
    std::fprintf(stderr, "Game audio unavailable (%s, 0x%08lx). No system audio will be captured.\n", where, static_cast<unsigned long>(hr));
    return 1;
}

class Completion final : public RuntimeClass<RuntimeClassFlags<ClassicCom>, FtmBase, IActivateAudioInterfaceCompletionHandler> {
public:
    Handle done{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
    AUDIOCLIENT_ACTIVATION_PARAMS params{};
    PROPVARIANT variant{};
    HRESULT result = E_UNEXPECTED;
    ComPtr<IAudioClient> client;

    STDMETHODIMP ActivateCompleted(IActivateAudioInterfaceAsyncOperation* operation) override {
        HRESULT activation = E_UNEXPECTED;
        ComPtr<IUnknown> active;
        result = operation->GetActivateResult(&activation, active.GetAddressOf());
        if (SUCCEEDED(result)) result = activation;
        if (SUCCEEDED(result)) result = active ? active.As(&client) : E_POINTER;
        SetEvent(done.value);
        return S_OK;
    }
};

// Bounded FIFO. WASAPI may emit no packets while the selected app is quiet.
// A fixed output clock advances with silence instead of shortening the stream.
class Samples {
    std::array<BYTE, chunk * 12> data_{};
    size_t read_ = 0;
    size_t count_ = 0;
public:
    void push(const BYTE* src, size_t length) {
        const size_t limit = data_.size();
        if (length > limit) {
            if (src) src += length - limit;
            length = limit;
        }
        if (count_ + length > limit) {
            const size_t drop = count_ + length - limit;
            read_ = (read_ + drop) % limit;
            count_ -= drop;
        }
        const size_t start = (read_ + count_) % limit;
        const size_t first = (std::min)(length, limit - start);
        if (src) {
            std::memcpy(data_.data() + start, src, first);
            std::memcpy(data_.data(), src + first, length - first);
        } else {
            std::memset(data_.data() + start, 0, first);
            std::memset(data_.data(), 0, length - first);
        }
        count_ += length;
    }
    void pop(std::array<BYTE, chunk>& dst) {
        const size_t length = (std::min)(count_, dst.size());
        const size_t first = (std::min)(length, data_.size() - read_);
        std::memcpy(dst.data(), data_.data() + read_, first);
        std::memcpy(dst.data() + first, data_.data(), length - first);
        std::memset(dst.data() + length, 0, dst.size() - length);
        read_ = (read_ + length) % data_.size();
        count_ -= length;
    }
    void clear() { read_ = 0; count_ = 0; }
};

HRESULT collect(IAudioCaptureClient* capture, Samples& pending) {
    // Bound each drain so a late capture callback can't starve output timing.
    for (unsigned i = 0; i < 32; ++i) {
        UINT32 frames = 0;
        HRESULT hr = capture->GetNextPacketSize(&frames);
        if (FAILED(hr) || frames == 0) return hr;
        BYTE* data = nullptr;
        DWORD flags = 0;
        hr = capture->GetBuffer(&data, &frames, &flags, nullptr, nullptr);
        if (hr == AUDCLNT_S_BUFFER_EMPTY) return S_OK;
        if (FAILED(hr)) return hr;
        if (flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY) pending.clear();
        if (frames != 0) pending.push((flags & AUDCLNT_BUFFERFLAGS_SILENT) ? nullptr : data, static_cast<size_t>(frames) * align);
        hr = capture->ReleaseBuffer(frames);
        if (FAILED(hr)) return hr;
    }
    return S_OK;
}

bool write_chunk(HANDLE output, const std::array<BYTE, chunk>& block) {
    DWORD sent = 0;
    while (sent < chunk) {
        DWORD size = 0;
        if (!WriteFile(output, block.data() + sent, chunk - sent, &size, nullptr) || !size) return false;
        sent += size;
    }
    return true;
}

int capture(DWORD pid, HANDLE output) {
    // Hold the process object for the entire session and stop when it exits.
    Handle target{OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid)};
    if (!target.value) return failure("selected process", HRESULT_FROM_WIN32(GetLastError()));
    DWORD target_session = 0;
    DWORD current_session = 0;
    if (!ProcessIdToSessionId(pid, &target_session) || !ProcessIdToSessionId(GetCurrentProcessId(), &current_session) ||
        target_session != current_session || WaitForSingleObject(target.value, 0) != WAIT_TIMEOUT)
        return failure("selected process is not running in this user session", E_ACCESSDENIED);

    ComScope com;
    if (FAILED(com.result)) return failure("COM", com.result);
    auto completion = Microsoft::WRL::Make<Completion>();
    if (!completion || !completion->done.value) return failure("activation event", E_OUTOFMEMORY);
    completion->params.ActivationType = AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK;
    completion->params.ProcessLoopbackParams.TargetProcessId = pid;
    completion->params.ProcessLoopbackParams.ProcessLoopbackMode = PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE;
    completion->variant.vt = VT_BLOB;
    completion->variant.blob.cbSize = static_cast<ULONG>(sizeof(completion->params));
    completion->variant.blob.pBlobData = reinterpret_cast<BYTE*>(&completion->params);

    ComPtr<IActivateAudioInterfaceAsyncOperation> operation;
    HRESULT hr = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, __uuidof(IAudioClient),
                                               &completion->variant, completion.Get(), operation.GetAddressOf());
    if (FAILED(hr)) return failure("process-loopback activation (requires Windows 11)", hr);
    HANDLE startup[] = {target.value, completion->done.value};
    const DWORD ready = WaitForMultipleObjects(2, startup, FALSE, 5000);
    if (ready == WAIT_OBJECT_0) return 0;
    if (ready != WAIT_OBJECT_0 + 1) return failure("process-loopback activation did not complete", HRESULT_FROM_WIN32(ERROR_TIMEOUT));
    if (FAILED(completion->result)) return failure("Windows process-loopback service", completion->result);
    auto client = completion->client;
    Handle samples{CreateEventW(nullptr, FALSE, FALSE, nullptr)};
    if (!samples.value) return failure("audio event", HRESULT_FROM_WIN32(GetLastError()));
    WAVEFORMATEX pcm{};
    pcm.wFormatTag = WAVE_FORMAT_PCM;
    pcm.nChannels = 2;
    pcm.nSamplesPerSec = rate;
    pcm.wBitsPerSample = 16;
    pcm.nBlockAlign = static_cast<WORD>(align);
    pcm.nAvgBytesPerSec = rate * align;
    hr = client->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK |
                            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, 0, 0, &pcm, nullptr);
    if (FAILED(hr)) return failure("PCM initialization", hr);
    hr = client->SetEventHandle(samples.value);
    if (FAILED(hr)) return failure("set capture notification", hr);
    ComPtr<IAudioCaptureClient> input;
    hr = client->GetService(__uuidof(IAudioCaptureClient), reinterpret_cast<void**>(input.GetAddressOf()));
    if (FAILED(hr)) return failure("capture service", hr);
    hr = client->Start();
    if (FAILED(hr)) return failure("start capture", hr);

    Samples pending;
    std::array<BYTE, chunk> block{};
    HANDLE active[] = {target.value, samples.value};
    auto next = Clock::now() + 25ms;
    int outcome = 0;
    for (;;) {
        if (WaitForSingleObject(target.value, 0) != WAIT_TIMEOUT) break;
        hr = collect(input.Get(), pending);
        if (FAILED(hr)) { outcome = failure("read process audio", hr); break; }
        const auto now = Clock::now();
        if (now >= next) {
            // Drop old packets after a long scheduling/output stall instead of catching up in a burst.
            if (now - next > 100ms) { pending.clear(); next = now; }
            pending.pop(block);
            if (!write_chunk(output, block)) break;
            next += 10ms;
            continue;
        }
        const auto wait = std::chrono::ceil<std::chrono::milliseconds>(next - now);
        const DWORD status = WaitForMultipleObjects(2, active, FALSE, static_cast<DWORD>(wait.count()));
        if (status == WAIT_OBJECT_0) break;
        if (status == WAIT_FAILED) { outcome = failure("wait for capture data", HRESULT_FROM_WIN32(GetLastError())); break; }
    }
    client->Stop();
    return outcome;
}
} // namespace

int wmain(int argc, wchar_t** argv) {
    if (argc != 2 || !*argv[1]) return failure("expected a selected game PID", E_INVALIDARG);
    DWORD pid = 0;
    for (const wchar_t* p = argv[1]; *p; ++p) {
        if (*p < L'0' || *p > L'9') return failure("invalid game PID", E_INVALIDARG);
        const DWORD digit = static_cast<DWORD>(*p - L'0');
        if (pid > ((std::numeric_limits<DWORD>::max)() - digit) / 10) return failure("invalid game PID", E_INVALIDARG);
        pid = pid * 10 + digit;
    }
    if (pid == 0 || pid == GetCurrentProcessId()) return failure("invalid game PID", E_INVALIDARG);
    const HANDLE output = GetStdHandle(STD_OUTPUT_HANDLE);
    const DWORD type = GetFileType(output);
    if (type != FILE_TYPE_PIPE && type != FILE_TYPE_DISK) return failure("stdout must be a binary pipe or file", E_INVALIDARG);
    return capture(pid, output);
}
