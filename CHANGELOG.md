# Changelog

## 2.0.0

### Fixed
- **Opening the app again** brings back the running window instead of starting a second copy.
- **Changing the Windows default device** is followed, without feeding audio back into itself.
- **Unplugged or disconnected devices** resume on their own when they return.

### Added
- **Delay per device**, so wired speakers can be lined up with Bluetooth.
- **Live level meters** inside each volume slider.
- **Light and dark appearance** that follows Windows.
- **A one-time message** on first close, explaining that the app stays in the tray.

### Changed
- **Rewritten in Rust** with a new window. No .NET runtime is needed.
- **Volume and delay apply at once**, with no Save button.
- **Settings from earlier versions are not carried over.** Uninstall the earlier version first.
