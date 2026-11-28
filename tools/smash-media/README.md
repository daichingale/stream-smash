# Smash Media 0.1.0

単独で使えるRust製のメディア処理CLIです。このクレートの公開APIをStream Smashも使用します。アプリと同じリポジトリで管理し、別の実行ファイルとしてビルドします。

```text
smash-media info "収録音声.wav"
smash-media ffmpeg -i input.mkv -c copy output.mp4
smash-media ffprobe -v error -show_streams input.mkv
```

| コマンド | 処理 |
| --- | --- |
| `info` | PCM・IEEE floatのRIFF/WAVEをRustで解析します。音声データは読み込まず、形式・チャンネル・サンプル数と時間を表示します。 |
| `ffmpeg` / `ffprobe` | 引数を既存のFFmpeg / FFprobeに渡し、標準入出力と終了コードを使います。 |

互換コマンドの実行先は `SMASH_MEDIA_FFMPEG` と `SMASH_MEDIA_FFPROBE` で指定できます。未指定の場合はPATHから検索します。Stream Smashではアプリ側の既存の設定を優先し、互換バックエンドを直接子プロセスとして起動するので、停止、ログ取得、配信の再接続に使うプロセス管理を維持します。

単体でビルドするには、リポジトリのルートで `cargo build --locked --release -p smash-media` を実行します。Windowsでは `target/release/smash-media.exe` に出力します。

互換性の対象はCLIの引数、出力形式、フィルター、終了コードです。現行のRust実装はWAVメタデータ読み取りに対応し、録画・変換・ネットワーク出力は互換バックエンドが担当します。Stream Smash経由の録画や配信の回帰確認には、ルートの `tests/recording_performance.py` と `tests/rtmp_reconnect.py` を使います。
