<a id="development-container"></a>

# 開発コンテナー

任意で利用できる Ubuntu 24.04 環境で、Docker と `wslc` の両方で Rust・GPUI をビルドできる。[共通 Dockerfile](../native/build/Dockerfile) の `devcontainer` ターゲットを使用する。Ubuntu の `rustup` パッケージが `rust-toolchain.toml` 指定のツールチェーンをインストールする。イメージには `cargo-deny`、`.config/nextest.toml` 指定の `cargo-nextest`、Linux CI が `ffmpeg-export` から取得するものと同じソースビルドの `ffmpeg`・`ffprobe` を含む。Windows の libmpv 描画、DPAPI、ネイティブ入力、NSIS パッケージは Windows で検証する。

<a id="open-the-workspace"></a>

## ワークスペースを開く

VS Code の Dev Containers 拡張機能をインストールし、リポジトリを開いて **Dev Containers: Reopen in Container** を実行する。イメージや設定を変更した後は **Dev Containers: Rebuild Container** を使う。

コンテナーエンジンは各端末で選択する。共有設定は wslc を含む Docker 互換エンジンに対応する。VS Code で wslc を使いホストの認証設定の共有を抑える場合は、ローカルの **User** 設定を次のようにする。端末固有の設定は共有構成にはコミットしない。

```json
{
  "dev.containers.dockerPath": "wslc",
  "dev.containers.copyGitConfig": false,
  "dev.containers.mountWaylandSocket": false
}
```

コンテナーの操作は、使用中の PC に適用される手順に従う。

<a id="isolation-and-security-boundaries"></a>

## 隔離と権限の範囲

イメージと `devcontainer.json` の既定値は Docker と wslc で共通に使える。wslc が受け付けない `--security-opt`、`--read-only`、`--pids-limit`、`--init` などの Docker 専用オプションは使わない。

- **ユーザー権限**　最小限の `ubuntu:24.04` を使い、SSH やクラウド CLI は同梱しない。既定の実行ユーザーは非 root の `vscode`。標準のコンテナー権限で `sudo apt-get` を使え、`/etc/sudoers.d/vscode` はパスワードなしの sudo を許可する。root のパスワードログインをロックし、`/usr/bin/sudo` 以外の実行ファイルの setuid・setgid を外している。sudo を使うプロセスはコンテナー内のシステムファイルやツールチェーンを変更できる。
- **インストール済みツール**　`/usr/bin` の Rust コマンドプロキシ、`/usr/local/rustup` のツールチェーン、`/usr/local/cargo/bin` の Cargo 拡張、`/usr/local/bin` の FFmpeg は root 所有で、通常の `vscode` プロセスからは読み取り専用。Cargo キャッシュは `CARGO_HOME=/workspaces/surtitle/work/cargo-home` に書く。
- **リソース制限**　`runArgs` では `--ulimit=nofile=1024:8192`、`--ulimit=nproc=2048:4096`、`--tmpfs=/tmp:rw,nosuid,nodev,exec,size=2g` を指定する。`exec` は `TempDir` でビルドするテストフィクスチャに必要である。ホスト全体の CPU・メモリ上限は wslc の `.wslconfig` または Docker エンジンの設定で指定する。
- **認証情報**　`remoteEnv` は `SSH_AUTH_SOCK` を空にし、`GIT_TERMINAL_PROMPT=0`、`GCM_INTERACTIVE=never` を設定する。`/etc/gitconfig` ではシステムの認証ヘルパーを解除する。
- **バインドマウント**　チェックアウトを `/workspaces/surtitle` で読み書き共有する。コンテナー内のコマンドはソース、未追跡ファイル、`.git/config`、`.git/hooks/` を変更できる。API キー、サービスアカウント JSON、`.env` はリポジトリに置かない。自動承認する作業は専用ブランチか `git worktree` で行い、ホスト側で Git を実行する前に `.git/hooks/` と `.git/config` を確認する。チェックアウトごとホストから分離するには **Dev Containers: Clone Repository in Container Volume** を使う。
- **ネットワーク**　コンテナー内の拡張機能（Cline など）が設定済み LLM API に接続できるよう、標準の外向き通信を有効にしている。`apt-get` の Ubuntu パッケージ取得、必要時の Cargo クレート取得にも使用する。

<a id="storage-and-sharing"></a>

## ストレージと共有

ソース・設定・Git・ロックファイルの変更はホストにも反映される。`.gitignore` は共有範囲を制限しない。`.dockerignore` はイメージのビルド入力を絞り込む。

`${devcontainerId}` ごとの名前付きボリューム（接尾辞 `work`）を `work` にマウントする。`work/cargo-home` の Cargo キャッシュ、`work/target` のビルド成果物、`work/resources` のリソース、テスト結果をホストの `work/` から分け、コンテナーの再起動・再ビルド後も維持する。新規ボリュームが非 root の所有権を引き継ぐよう、イメージ内の `/workspaces/surtitle/work` は空で `vscode:vscode` 所有にする。

コンテナーには次の環境変数が設定される。出力先を明示的に上書きすると、ボリューム外にも出力できる。

| 変数 | 値 |
| --- | --- |
| `CARGO_HOME` | `/workspaces/surtitle/work/cargo-home` |
| `CARGO_TARGET_DIR` | `/workspaces/surtitle/work/target` |
| `SURTITLE_RESOURCE_DIR` | `/workspaces/surtitle/work/resources` |
| `SURTITLE_TEST_FFMPEG` | `/usr/local/bin/ffmpeg` |

<a id="development"></a>

## 開発と検証

[テストガイド](../docs/testing.md) のコマンドを実行する。イメージには固定版 GPUI のコンパイルと共通のサービス・コンポーネントのテストに必要な X11・Wayland ヘッダーと Vulkan ライブラリを含む。製品デスクトップの起動は Windows に対応する。Windows グラフィックス、再生、IME、GPU 効率の確認には **Dev Containers: Reopen Folder Locally** で Windows に戻って実行する。
