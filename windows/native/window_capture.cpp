// Window-only capture for Stream Smash. stdout is raw BGRA; stderr is diagnostics.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d11_4.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <winrt/Windows.Foundation.Metadata.h>
#include <winrt/Windows.Graphics.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <winrt/Windows.Graphics.DirectX.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cwchar>
#include <limits>
#include <memory>
#include <stdexcept>
#include <thread>
#include <utility>
#include <vector>

namespace {
using namespace winrt::Windows::Graphics;
using namespace winrt::Windows::Graphics::Capture;
using namespace winrt::Windows::Graphics::DirectX;
using namespace winrt::Windows::Graphics::DirectX::Direct3D11;
using Clock = std::chrono::steady_clock;

constexpr auto format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
constexpr std::uint32_t opaqueBlack = 0xff000000;
constexpr int buffers = 2;

std::uint64_t decimal(const wchar_t* value, std::uint64_t maximum)
{
    std::uint64_t n = 0;
    if (!value || !*value) throw std::invalid_argument("missing decimal argument");
    for (auto p = value; *p; ++p) {
        if (*p < L'0' || *p > L'9') throw std::invalid_argument("invalid decimal argument");
        auto digit = static_cast<unsigned>(*p - L'0');
        if (n > maximum / 10 || (n == maximum / 10 && digit > maximum % 10))
            throw std::invalid_argument("decimal argument out of range");
        n = n * 10 + digit;
    }
    if (!n) throw std::invalid_argument("zero is not valid here");
    return n;
}

bool matches(HWND window, DWORD pid)
{
    DWORD owner = 0;
    return window && window != GetDesktopWindow() && window != GetShellWindow()
        && IsWindow(window) && GetAncestor(window, GA_ROOT) == window
        && GetWindowThreadProcessId(window, &owner) != 0 && owner == pid;
}

bool displayable(HWND window)
{
    DWORD affinity = WDA_NONE;
    return IsWindowVisible(window) && !IsIconic(window)
        && (!GetWindowDisplayAffinity(window, &affinity) || affinity == WDA_NONE);
}

bool validSource(SizeInt32 size)
{
    return size.Width > 0 && size.Height > 0
        && size.Width <= 8192 && size.Height <= 8192
        && std::int64_t(size.Width) * size.Height <= 16777216;
}

IDirect3DDevice wrap(ID3D11Device* device)
{
    winrt::com_ptr<IDXGIDevice> dxgi;
    winrt::check_hresult(device->QueryInterface(__uuidof(IDXGIDevice), dxgi.put_void()));
    winrt::com_ptr<::IInspectable> inspectable;
    winrt::check_hresult(CreateDirect3D11DeviceFromDXGIDevice(dxgi.get(), inspectable.put()));
    return inspectable.as<IDirect3DDevice>();
}

GraphicsCaptureItem itemFor(HWND window)
{
    auto factory = winrt::get_activation_factory<GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
    GraphicsCaptureItem item{nullptr};
    winrt::check_hresult(factory->CreateForWindow(
        window, winrt::guid_of<IGraphicsCaptureItem>(), winrt::put_abi(item)));
    return item;
}

winrt::com_ptr<ID3D11Texture2D> textureOf(Direct3D11CaptureFrame const& frame)
{
    auto access = frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
    winrt::com_ptr<ID3D11Texture2D> texture;
    winrt::check_hresult(access->GetInterface(__uuidof(ID3D11Texture2D), texture.put_void()));
    return texture;
}

struct Readback {
    winrt::com_ptr<ID3D11Texture2D> staging;
    unsigned width = 0, height = 0;
    unsigned mappedWidth = 0;
    std::vector<unsigned> xOffsets;

    bool copy(Direct3D11CaptureFrame const& frame, SizeInt32 size, ID3D11Device* device,
              ID3D11DeviceContext* context, std::vector<std::uint32_t>& out,
              int outWidth, int outHeight)
    {
        auto texture = textureOf(frame);
        D3D11_TEXTURE2D_DESC surface{};
        texture->GetDesc(&surface);
        auto w = static_cast<unsigned>(size.Width), h = static_cast<unsigned>(size.Height);
        if (surface.Format != DXGI_FORMAT_B8G8R8A8_UNORM || surface.SampleDesc.Count != 1
            || surface.Width < w || surface.Height < h) return false;

        if (!staging || w != width || h != height) {
            staging = nullptr;
            D3D11_TEXTURE2D_DESC desc{};
            desc.Width = w;
            desc.Height = h;
            desc.MipLevels = 1;
            desc.ArraySize = 1;
            desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
            desc.SampleDesc.Count = 1;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            winrt::check_hresult(device->CreateTexture2D(&desc, nullptr, staging.put()));
            width = w;
            height = h;
        }
        // Fit the window into the fixed stream canvas, never copying outside ContentSize.
        int fitW = outWidth;
        int fitH = std::max(1, static_cast<int>(std::int64_t(outWidth) * h / w));
        if (fitH > outHeight) {
            fitH = outHeight;
            fitW = std::max(1, static_cast<int>(std::int64_t(outHeight) * w / h));
        }
        int left = (outWidth - fitW) / 2, top = (outHeight - fitH) / 2;
        if (fitW != static_cast<int>(w)
            && (mappedWidth != w || xOffsets.size() != static_cast<std::size_t>(fitW))) {
            xOffsets.resize(fitW);
            for (int x = 0; x < fitW; ++x)
                xOffsets[x] = static_cast<unsigned>(static_cast<std::size_t>(x) * w / fitW);
            mappedWidth = w;
        }
        D3D11_BOX box{0, 0, 0, w, h, 1};
        context->CopySubresourceRegion(staging.get(), 0, 0, 0, 0, texture.get(), 0, &box);

        D3D11_MAPPED_SUBRESOURCE mapped{};
        winrt::check_hresult(context->Map(staging.get(), 0, D3D11_MAP_READ, 0, &mapped));
        if (mapped.RowPitch < w * 4) {
            context->Unmap(staging.get(), 0);
            return false;
        }

        std::fill(out.begin(), out.end(), opaqueBlack);
        auto pixels = static_cast<const std::uint8_t*>(mapped.pData);
        for (int y = 0; y < fitH; ++y) {
            auto sy = static_cast<std::size_t>(y) * h / fitH;
            auto from = reinterpret_cast<const std::uint32_t*>(pixels + sy * mapped.RowPitch);
            auto to = out.data() + static_cast<std::size_t>(y + top) * outWidth + left;
            if (fitW == static_cast<int>(w)) {
                for (int x = 0; x < fitW; ++x) to[x] = from[x] | opaqueBlack;
            } else {
                for (int x = 0; x < fitW; ++x)
                    to[x] = from[xOffsets[x]] | opaqueBlack;
            }
        }
        context->Unmap(staging.get(), 0);
        return true;
    }
};

bool writeFrame(HANDLE pipe, std::vector<std::uint32_t> const& frame)
{
    auto bytes = reinterpret_cast<const std::uint8_t*>(frame.data());
    auto remaining = frame.size() * sizeof(std::uint32_t);
    while (remaining) {
        DWORD written = 0;
        auto count = static_cast<DWORD>(std::min<std::size_t>(remaining, 1024 * 1024));
        if (!WriteFile(pipe, bytes, count, &written, nullptr)) {
            auto error = GetLastError();
            if (error == ERROR_BROKEN_PIPE || error == ERROR_NO_DATA) return false;
            winrt::throw_hresult(HRESULT_FROM_WIN32(error));
        }
        if (!written) return false;
        bytes += written;
        remaining -= written;
    }
    return true;
}

int capture(HWND window, DWORD pid, int width, int height, int fps, HANDLE output)
{
    if (!matches(window, pid)) throw std::invalid_argument("selected window no longer belongs to the selected process");
    if (!displayable(window)) throw std::runtime_error("restore or select a visible, unprotected window");
    if (!GraphicsCaptureSession::IsSupported()) throw std::runtime_error("Windows Graphics Capture is unavailable");

    winrt::com_ptr<ID3D11Device> device;
    winrt::com_ptr<ID3D11DeviceContext> context;
    winrt::check_hresult(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION,
        device.put(), nullptr, context.put()));
    if (auto setting = context.try_as<ID3D11Multithread>()) setting->SetMultithreadProtected(TRUE);
    auto wrapped = wrap(device.get());
    if (!matches(window, pid)) throw std::invalid_argument("selected window changed before capture");
    auto item = itemFor(window);
    auto size = item.Size();
    if (!validSource(size)) throw std::runtime_error("selected window size is unsupported");
    auto closed = std::make_shared<std::atomic<bool>>(false);
    auto closedSubscription = item.Closed(winrt::auto_revoke,
        [closed](auto const&, auto const&) noexcept { closed->store(true); });
    auto pool = Direct3D11CaptureFramePool::CreateFreeThreaded(wrapped, format, buffers, size);
    auto session = pool.CreateCaptureSession(item);
    if (winrt::Windows::Foundation::Metadata::ApiInformation::IsPropertyPresent(
        L"Windows.Graphics.Capture.GraphicsCaptureSession", L"IsCursorCaptureEnabled")) {
        try { session.IsCursorCaptureEnabled(false); } catch (winrt::hresult_error const&) {}
    }
    // Keep the system's capture indicator and never capture a monitor as fallback.
    session.StartCapture();

    Readback readback;
    std::vector<std::uint32_t> pixels(std::size_t(width) * height, opaqueBlack);
    bool initialFrame = false;
    auto started = Clock::now();
    auto next = started;
    auto interval = std::chrono::nanoseconds(1000000000 / fps);
    while (!closed->load() && matches(window, pid)) {
        bool visible = displayable(window);
        Direct3D11CaptureFrame newest{nullptr};
        for (int i = 0; i < buffers; ++i) {
            auto nextFrame = pool.TryGetNextFrame();
            if (!nextFrame) break;
            if (newest) newest.Close();
            newest = std::move(nextFrame);
        }
        if (!visible) {
            std::fill(pixels.begin(), pixels.end(), opaqueBlack);
        } else if (newest) {
            auto current = newest.ContentSize();
            if (validSource(current)) {
                if (current.Width != size.Width || current.Height != size.Height) {
                    newest.Close();
                    newest = nullptr;
                    size = current;
                    pool.Recreate(wrapped, format, buffers, size);
                    readback.staging = nullptr;
                    std::fill(pixels.begin(), pixels.end(), opaqueBlack);
                } else if (readback.copy(newest, current, device.get(), context.get(), pixels, width, height)) {
                    initialFrame = true;
                } else {
                    std::fill(pixels.begin(), pixels.end(), opaqueBlack);
                }
            } else {
                std::fill(pixels.begin(), pixels.end(), opaqueBlack);
            }
        }
        if (newest) newest.Close();
        if (closed->load() || !matches(window, pid)) break;
        if (!displayable(window)) std::fill(pixels.begin(), pixels.end(), opaqueBlack);

        if (!initialFrame && Clock::now() - started >= std::chrono::seconds(5))
            throw std::runtime_error("no capture frames; try restoring the game or using borderless windowed mode");
        if (initialFrame && !writeFrame(output, pixels)) return 0;
        auto now = Clock::now();
        next += interval;
        if (next < now) next = now;
        std::this_thread::sleep_until(next);
    }
    return 0;
}
}

int wmain(int argc, wchar_t** argv)
{
    if (argc != 6) {
        std::fputs("Usage: ss-window-capture.exe HWND PID WIDTH HEIGHT FPS\n", stderr);
        return 2;
    }
    try {
        auto address = decimal(argv[1], std::numeric_limits<std::uintptr_t>::max());
        auto window = reinterpret_cast<HWND>(static_cast<std::uintptr_t>(address));
        auto pid = static_cast<DWORD>(decimal(argv[2], std::numeric_limits<DWORD>::max()));
        auto width = static_cast<int>(decimal(argv[3], 3840));
        auto height = static_cast<int>(decimal(argv[4], 2160));
        auto fps = static_cast<int>(decimal(argv[5], 60));
        auto output = GetStdHandle(STD_OUTPUT_HANDLE);
        if (((width | height) & 1) || !output || output == INVALID_HANDLE_VALUE
            || GetFileType(output) == FILE_TYPE_CHAR) {
            throw std::invalid_argument("use even output dimensions and redirect stdout");
        }

        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        winrt::init_apartment(winrt::apartment_type::multi_threaded);
        struct ApartmentGuard { ~ApartmentGuard() { winrt::uninit_apartment(); } } guard;
        return capture(window, pid, width, height, fps, output);
    } catch (winrt::hresult_error const& error) {
        auto message = winrt::to_string(error.message());
        std::fprintf(stderr, "Window capture failed (0x%08x): %s\n",
            static_cast<unsigned>(error.code().value), message.c_str());
    } catch (std::exception const& error) {
        std::fprintf(stderr, "Window capture failed: %s\n", error.what());
    }
    return 1;
}
