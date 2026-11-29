# Smash Media 0.3.0

録画、RTMP(S)配信、ファイル変換を行うRust製CLIです。Windowsでは展開先でPowerShellを開き、同梱の `smash-media.exe` を使えます。DirectShow録画、RTMP(S)配信、下記以外の変換にはFFmpegが必要です。縦型ショートの書き出しにはFFprobeも必要です。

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

`--copy` はMP4・MKV・WebM向けです。入力コーデックが出力先に対応している場合に、再エンコードせず最初の映像と音声を移します。変換は同名の既存ファイルを保護します。

## その他のコマンド

- `smash-media info INPUT.wav` はPCM・IEEE floatのWAVをRustで解析します。FFmpegは不要です。
- `smash-media ffmpeg ARGS...` と `smash-media ffprobe ARGS...` は互換バックエンドに引数を渡します。
- `SMASH_MEDIA_FFMPEG` と `SMASH_MEDIA_FFPROBE` で実行先を指定できます。録画・配信・変換では、既存のアプリ側の実行先設定を優先します。

単体でビルドするには、リポジトリのルートで `cargo build --locked --release -p smash-media` を実行します。Stream Smashも同じRustの録画・配信処理を利用します。
