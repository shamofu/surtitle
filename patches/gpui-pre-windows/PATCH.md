# Windows accessibility and callback lifecycle

This is the acquired `gpui-pre-windows` 0.3.15 crate (Apache-2.0), corresponding
to Zed `gpui_windows` at `a36d4850f3c087bfef8a3552e2e15d72d97efdf4`.
`Cargo.toml.orig` and `LICENSE-APACHE` retain its upstream metadata and license.
No generated Cargo cache files are included.
The acquired crates.io archive SHA-256 is
`b0613af77cece0b3ed9086a77a4f799010ff9f0ce2be32766e5eea738a7c1858`.

Surtitle's accessibility change retires each window's AccessKit adapter at
`WM_DESTROY`, before close callbacks and before the HWND becomes invalid.
The slot is cleared before entering COM, so nested `WM_GETOBJECT` cannot
return the retiring provider. It also sends Microsoft's documented null
`UiaReturnRawElementProvider` destruction notification. This applies to main
and owned windows; it does not disable accessibility while a window is alive.

Without retirement, a retained UIA child can call `ClientToScreen` on a dead
HWND and abort inside AccessKit. Null notification alone reproduces that abort.
The hidden-window regression retains UIA children across destruction and expects
`UIA_E_ELEMENTNOTAVAILABLE`, including an owned-window case. It performs no
foreground activation or physical input. Run on Windows with:

`cargo test -p gpui-pre-windows --lib destroyed_window_retained_uia_provider_is_unavailable --locked`

The manifest adds `Win32_UI_Accessibility` for the documented destruction API.
Remove this accessibility change when upstream retires its adapter before HWND
destruction and passes the retained-provider regression. In-flight COM operations
are not cancelled; this does not resolve every concurrent AccessKit race.

## Video composition and paint order

The Windows backend registers the video surface as a GPUI NativeView. Its
ordered scene primitive clears the clipped viewport in the GPUI surface,
preserving later overlays. A transparent GPUI input region above the view
handles both the video and its letterbox. The upper DirectComposition target
publishes the surface update and staged video placement in one transaction.
The lower target supplies opaque backing beneath native child windows.
The backend tests exercise both alpha-clear paths, ownership across detach,
and actual compositor pixels from the renderer and the native Player.

## Owned dialogs

Apply the final placement while hidden and reveal only after the first
submitted renderer frame. Report destruction after the owner is re-enabled,
so a continuation can open the next dialog exactly once.

The Windows fork can be removed once the GPUI Kit backend available to this
project passes the same NativeView composition and input tests, first-frame
dialog reveal, clipboard contention, and retained-provider and close lifecycle
tests on Windows.

## Deferred display notifications

Restoring saved window placement can synchronously deliver `WM_MOVE` while
`Application::run` still holds GPUI's mutable App borrow. A monitor change then
called GPUI's display observer immediately, causing a second App borrow and an
abort across the native window procedure. `WM_DISPLAYCHANGE` shares that path.

Upstream stores the current display immediately and schedules its observer
on the foreground executor. Surtitle keeps only a weak window reference in that
task. Closing retires the observer. As a result,
queued notifications and a callback that closes its own window cannot invoke or
reinstall an observer after close. Remove this change when upstream provides
equivalent scheduling and passes the regression below.

The subprocess regression opens only hidden, unfocused GPUI windows and sends
`WM_DISPLAYCHANGE` during the real startup App borrow. It verifies deferred
delivery through GPUI's actual observer, immediate native display state, App
responsiveness, close before delivery, and close during delivery. It needs no
second monitor, physical input, or scaling change. Run on Windows with:

`cargo test -p gpui-pre-windows --lib startup_display_change_is_deferred_and_pending_notifications_respect_close --locked`

## Null-safe credential pointer access

`read_credentials` and `tests::round_trip_credential` in `src/platform.rs` convert the `CredReadW` output pointer via `credentials.as_ref()` instead of raw `&*credentials` dereferencing, adding a null check in the test helper and freeing only non-null pointers. In the published 0.3.15 archive the production path checks for null before dereferencing, while the test helper still dereferences the raw output. Remove this change when upstream adopts null-safe `as_ref()` access in both call sites.

Sources:
- [Pinned GPUI backend](https://github.com/zed-industries/zed/blob/a36d4850f3c087bfef8a3552e2e15d72d97efdf4/crates/gpui_windows/src/events.rs)
- [Microsoft destruction notification](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationcoreapi/nf-uiautomationcoreapi-uiareturnrawelementprovider#remarks)
