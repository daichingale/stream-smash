@echo off
setlocal
pushd "%~dp0" || exit /b 1
cargo build --workspace --release --locked
if errorlevel 1 goto fail
set "csc=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if not exist "%csc%" set "csc=%WINDIR%\Microsoft.NET\Framework\v4.0.30319\csc.exe"
if not exist "%csc%" (
    echo Windows .NET Framework compiler not found.
    goto fail
)
"%csc%" /nologo /codepage:65001 /optimize+ /target:winexe /out:target\release\StreamSmash.exe /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.Web.Extensions.dll /resource:windows\mobile.html,StreamSmash.Mobile windows\Launcher.cs windows\PreviewPane.cs windows\PreviewFeed.cs windows\StudioColors.cs windows\ProcessUsage.cs windows\MobileRemote.cs windows\MobilePairing.cs windows\PairingQr.cs windows\LiveLink.cs windows\FunnelSetup.cs windows\GameWindow.cs
if errorlevel 1 goto fail
set "vswhere=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if defined VCToolsInstallDir goto native
if not exist "%vswhere%" (
    echo Install Visual Studio Build Tools with Desktop development with C++ and a Windows 11 SDK.
    goto fail
)
for /f "usebackq delims=" %%i in (`"%vswhere%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "vsroot=%%i"
if not defined vsroot goto fail
call "%vsroot%\VC\Auxiliary\Build\vcvars64.bat"
if errorlevel 1 goto fail
:native
cl /nologo /std:c++20 /EHsc /O2 /MT /utf-8 /D_WIN32_WINNT=0x0A00 /I "%WindowsSdkDir%Include\%WindowsSDKVersion%cppwinrt" /Fo:target\release\window_capture.obj /Fe:target\release\ss-window-capture.exe windows\native\window_capture.cpp /link d3d11.lib dxgi.lib windowsapp.lib user32.lib
if errorlevel 1 goto fail
cl /nologo /std:c++17 /EHsc /O2 /MT /utf-8 /D_WIN32_WINNT=0x0A00 /Fo:target\release\game_audio.obj /Fe:target\release\ss-game-audio.exe windows\native\game_audio.cpp /link mmdevapi.lib ole32.lib
if errorlevel 1 goto fail
echo Built target\release\StreamSmash.exe
echo Built target\release\smash-media.exe
popd
exit /b 0
:fail
popd
exit /b 1
