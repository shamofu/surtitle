# Development container

The optional Ubuntu 24.04 environment supports Rust and GPUI compilation with Docker and `wslc`. It uses the `devcontainer` target in the [shared Dockerfile](../native/build/Dockerfile). Ubuntu's `rustup` package installs the toolchain selected by `rust-toolchain.toml`. The image also includes `cargo-deny`, the `cargo-nextest` version from `.config/nextest.toml` and the same source-built `ffmpeg` and `ffprobe` that Linux CI obtains from the `ffmpeg-export` target. Windows libmpv rendering, DPAPI, native input, and NSIS packaging require Windows.

## Open the workspace

Install the VS Code Dev Containers extension, open this repository and run **Dev Containers: Reopen in Container**. Use **Dev Containers: Rebuild Container** after changing the image or configuration.

Choose the container engine in local tooling. The shared configuration supports Docker-compatible engines, including wslc. To use wslc in VS Code and keep host credentials out of the container, set the following in your local **User** settings (do not commit host-specific settings to shared configuration):

```json
{
  "dev.containers.dockerPath": "wslc",
  "dev.containers.copyGitConfig": false,
  "dev.containers.mountWaylandSocket": false
}
```

Follow the container-operation rules for the current machine.

## Isolation and security boundaries

The image and `devcontainer.json` apply container defaults that remain compatible with both Docker and `wslc` (avoiding Docker-only flags such as `--security-opt`, `--read-only`, `--pids-limit`, or `--init` that `wslc` does not accept):

- **Non-root default with `sudo` for `apt-get`**: Built from minimal `ubuntu:24.04` without SSH or cloud CLIs. Container processes run as non-root `vscode` by default with standard container capabilities so `sudo apt-get` works inside the container (`/etc/sudoers.d/vscode` grants passwordless `sudo`). Root login is password-locked, and setuid/setgid bits are stripped from all binaries except `/usr/bin/sudo`.
- **Root-owned preinstalled toolchain.** The Rust command proxies in `/usr/bin`, installed toolchain in `/usr/local/rustup`, Cargo extensions in `/usr/local/cargo/bin` and FFmpeg tools in `/usr/local/bin` are read-only to normal `vscode` processes. Cargo writes its cache to `CARGO_HOME=/workspaces/surtitle/work/cargo-home`.
- **Resource bounds**: `runArgs` sets `--ulimit=nofile=1024:8192`, `--ulimit=nproc=2048:4096`, and a bounded `--tmpfs=/tmp:rw,nosuid,nodev,exec,size=2g` (`exec` is required for test fixtures compiled in `TempDir`). Apply host-level CPU/memory caps via `.wslconfig` (for wslc) or Docker engine settings.
- **Reduced credential exposure**: `remoteEnv` clears `SSH_AUTH_SOCK` and sets `GIT_TERMINAL_PROMPT=0` / `GCM_INTERACTIVE=never`, and `/etc/gitconfig` clears system credential helpers.

What this configuration does **not** block when using a bind-mounted workspace:

- **In-container root actions via `sudo`**: Because `vscode` has passwordless `sudo` for running `apt-get`, commands run inside the container (including automated agent commands) can modify container-local system files and preinstalled toolchains.
- **Workspace and `.git` writes**: The checkout is shared read/write at `/workspaces/surtitle`, so automated commands inside the container can edit source files, untracked files (including a root `.env` if present), `.git/config`, and `.git/hooks/`. Never store API keys, service-account JSON, or `.env` files inside the repository. Use a dedicated branch or `git worktree` for auto-approved runs, and inspect `.git/hooks/` and `.git/config` before running host-side `git` commands. For full workspace separation from the host checkout, use **Dev Containers: Clone Repository in Container Volume**.
- **Outbound network access**: Standard container networking stays enabled so in-container extensions (such as Cline) can reach their configured LLM API endpoints, `apt-get` can fetch Ubuntu packages, and `cargo` can fetch crates when needed.

## Storage and sharing

The checkout is shared read/write at `/workspaces/surtitle`. Source, configuration, Git and lockfile edits appear on the host. `.gitignore` does not restrict sharing; `.dockerignore` filters image build inputs.

A named volume scoped to `${devcontainerId}` keeps build outputs and Cargo caches separate from host `work/` and retains them across restarts and rebuilds:

| Volume suffix | Workspace path | Contents |
| --- | --- | --- |
| `work` | `work` | Cargo caches (`work/cargo-home`), build targets (`work/target`), prepared resources (`work/resources`), and test results |

`work/resources` and `work/cargo-home` use the existing `work` volume. Keep `/workspaces/surtitle/work` empty and owned by `vscode:vscode` in the image so newly created volumes inherit non-root ownership without needing `sudo`.

The container sets `CARGO_HOME=/workspaces/surtitle/work/cargo-home`, `CARGO_TARGET_DIR=/workspaces/surtitle/work/target`, `SURTITLE_RESOURCE_DIR=/workspaces/surtitle/work/resources`, and `SURTITLE_TEST_FFMPEG=/usr/local/bin/ffmpeg`. Explicit output overrides can bypass isolation.

## Development

Run the commands in the [test guide](../docs/testing.md). The image includes X11/Wayland headers and Vulkan libraries for compiling the pinned GPUI dependency and running shared service/component tests. The product desktop entry point currently supports Windows only.

Linux compilation and fake-platform tests do not verify Windows graphics, playback, IME or GPU efficiency. Use **Dev Containers: Reopen Folder Locally** for Windows desktop verification.
