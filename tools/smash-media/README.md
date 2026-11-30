# Smash Media 0.6.0

録画、RTMP(S)配信、ファイル変換を行うRust製CLIです。Windowsでは展開先でPowerShellを開き、同梱の `smash-media.exe` を使えます。GStreamerとFFmpegのバックエンドを選べます。

## AI補間

[RIFE ncnn Vulkan](https://github.com/nihui/rife-ncnn-vulkan/releases) を展開し、GStreamerランタイムを入れます。RIFEの実行ファイルと `rife-v4.6` ディレクトリを `smash-media.exe` と同じフォルダに置くか、以下のように実行ファイルの位置を指定します。

```powershell
$env:SMASH_MEDIA_RIFE = 'C:\Tools\RIFE\rife-ncnn-vulkan.exe'
.\smash-media.exe interpolate "録画.mkv" "録画-60fps.mp4"
```

元が30fpsなら60fps、29.97fpsなら59.94fpsでH.264 MP4に書き出し、最初の音声トラックをAACで保存します。元動画はそのまま残ります。モデルの場所を変える場合は `SMASH_MEDIA_RIFE_MODEL`、GPU番号を指定する場合は `SMASH_MEDIA_RIFE_GPU` を使います。GPUの自動選択が初期設定で、`-1` でCPU実行を選べます。圧縮前のフレームを一時保存するため、書き出し先に空き容量が必要です。ゲーム画面の急な切り替わりや字幕で補間の乱れが出る場合があります。

## GStreamerで録画・配信・エンコード

Windows x64では [公式のGStreamer MSVC x86-64ランタイム](https://gstreamer.freedesktop.org/download/#windows) をインストールします。標準の場所は自動検出します。別の場所に入れた場合はGStreamerの `bin` をPATHに追加します。LinuxではGStreamerのツールとbase・good・bad・uglyの各プラグイン、`gst-discoverer-1.0` が必要です。対応形式は利用できるOSコーデックとプラグインに依存します。GStreamerモードはGStreamer本体・base・good・bad・ugly・Editing Servicesのプラグインを使います。WindowsのカメラやGPUは、機器とドライバーが対応するモードで使えます。

```powershell
$env:SMASH_MEDIA_BACKEND = 'gstreamer'
.\smash-media.exe record --test-pattern --seconds 10 --output-dir ".\録画"
.\smash-media.exe devices --names
$env:SMASH_MEDIA_RTMP_URL = 'rtmps://配信先/配信キー'
.\smash-media.exe stream --video-device "キャプチャー機器名" --audio-device default --output-dir ".\録画"
Remove-Item Env:SMASH_MEDIA_RTMP_URL
.\smash-media.exe convert "試合.mkv" "共有用.webm"
.\smash-media.exe convert "試合.mkv" "音声.flac"
```

録画・配信・変換単位で選ぶには `--backend gstreamer` を指定します。`auto` はFFmpegを起動できればそちらを優先します。GStreamerの機器入力はWindows Media FoundationとWASAPIを使います。切断と再接続は専用の配信プロセスで処理し、ローカルのMKV録画を継続します。録画中のリプレイは再エンコードせずに保存し、保存時点で閉じた約2秒単位の断片を使います。

`short OUTPUT.mp4 RECORDING.mkv ...` は、マーカーや保存済みの見せ場を使い、最大54秒、720×1280・30fpsの動画を作ります。GStreamerモードでは Editing Services（`ges-launch-1.0`）を使用します。

## FFmpeg不要の処理

```powershell
.\smash-media.exe convert "素材.y4m" "素材.avi"
.\smash-media.exe trim-wave "音声.wav" "先頭10秒.wav" 0 480000
```

- YUV4MPEG2はファイルまたは標準入力（`convert - OUTPUT.avi`）から読み込めます。8ビット4:2:0のプログレッシブ映像を画素値とフレームレートを保ったまま非圧縮I420 AVIに格納します。映像専用、最大3840×2160、RIFFの約4 GiBまでです。
- WAVは開始フレームを含み、終了フレームの直前までを抽出します。48 kHzの例では0から480000までが10秒です。PCMとIEEE floatに対応し、元のチャンネル、ビット深度、サンプルレート、サンプル値を保ちます。補助メタデータは出力時に省きます。
- 回帰テストは `cargo build --locked --release -p smash-media` の後に `python tests/native_media.py` を実行します。変換にはFFmpeg・FFprobeのない環境を使い、テスト側ではFFmpegでAVIの画素値を照合します。

## 録画・配信

```powershell
.\smash-media.exe record --test-pattern --size 1280x720 --fps 60 --seconds 10 --output-dir ".\録画"
.\smash-media.exe devices
.\smash-media.exe record --video-device "キャプチャー機器名" --audio-device "音声機器名" --output-dir ".\録画"
$env:SMASH_MEDIA_RTMP_URL = 'rtmps://配信先/配信キー'
.\smash-media.exe stream --video-device "キャプチャー機器名" --audio-device "音声機器名" --output-dir ".\録画"
Remove-Item Env:SMASH_MEDIA_RTMP_URL
```

ファイルを入力する場合は `--input "試合.mkv"` を使います。配信中もMKVを保存し、接続が切れたときは録画を続けながら再接続します。停止は `q` を入力してEnterを押します。画質、エンコーダー、プレビュー、オーバーレイの指定方法は `--help` で確認できます。

## 変換

```powershell
.\smash-media.exe convert "試合.mkv" "共有用.mp4"
.\smash-media.exe convert "試合.mkv" "編集用.mp4" --copy
.\smash-media.exe convert "試合.mkv" "音声.wav"
```

| 出力 | 標準の変換 |
| --- | --- |
| MP4 / MKV | H.264映像とAAC音声 |
| WebM | VP9映像とOpus音声 |
| M4A | AAC音声 |
| WAV | 16-bit PCM音声 |
| MP3 | MP3音声 |
| FLAC | FLAC音声 |
| Ogg | Vorbis音声 |

`--copy` はMP4・MKV・WebM向けです。入力コーデックが出力先に対応している場合に、再エンコードせず最初の映像と音声を移します。変換は同名の既存ファイルを保護します。

## その他のコマンド

- `smash-media info INPUT.wav` はPCM・IEEE floatのWAVをRustで解析します。FFmpegは不要です。
- `smash-media ffmpeg ARGS...` と `smash-media ffprobe ARGS...` は互換バックエンドに引数を渡します。
- `SMASH_MEDIA_FFMPEG` と `SMASH_MEDIA_FFPROBE` で実行先を指定できます。録画・配信・変換では、既存のアプリ側の実行先設定を優先します。

単体でビルドするには、リポジトリのルートで `cargo build --locked --release -p smash-media` を実行します。Stream Smashも同じRustの録画・配信処理を利用します。
