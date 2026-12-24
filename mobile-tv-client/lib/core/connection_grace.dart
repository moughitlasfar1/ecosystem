import 'dart:async';

/// Holds `displayConnected = true` for a silent grace period (default 3s)
/// on brief Wi-Fi drops or laptop wake before flipping status UI to amber.
class ConnectionGraceTracker {
  final Duration gracePeriod;
  final void Function(bool connected)? onChanged;
  Timer? _timer;
  bool _displayConnected = false;
  bool _rawConnected = false;

  ConnectionGraceTracker({
    this.gracePeriod = const Duration(seconds: 3),
    this.onChanged,
  });

  bool get displayConnected => _displayConnected;
  bool get rawConnected => _rawConnected;

  void update(bool connected) {
    _rawConnected = connected;
    if (connected) {
      _timer?.cancel();
      _timer = null;
      if (!_displayConnected) {
        _displayConnected = true;
        onChanged?.call(true);
      }
      return;
    }

    if (!_displayConnected) {
      return;
    }
    if (_timer != null) return;
    _timer = Timer(gracePeriod, () {
      _timer = null;
      if (!_rawConnected && _displayConnected) {
        _displayConnected = false;
        onChanged?.call(false);
      }
    });
  }

  void dispose() {
    _timer?.cancel();
    _timer = null;
  }
}

/// Smart Auto-Target default:
/// Prefer `tv` if TV is actively playing media, otherwise `pc` if PC is playing/connected,
/// otherwise `tv` if only TV is connected, else `pc`.
String chooseSmartInitialTarget({
  required bool tvPlaying,
  required bool pcPlaying,
  required bool pcConnected,
  required bool tvConnected,
}) {
  if (tvPlaying) return 'tv';
  if (pcPlaying || pcConnected) return 'pc';
  if (tvConnected) return 'tv';
  return 'pc';
}
