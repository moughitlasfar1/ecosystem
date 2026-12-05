import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';

import '../core/encrypted_cast_proxy.dart';
import '../core/pairing_service.dart';

/// Embedded Android TV LAN media player backed by `media_kit` (ExoPlayer/libmpv).
/// Supports end-to-end AEAD-encrypted `cast_out` streams over `:8900` via
/// [EncryptedCastProxy], with fallback to IP-bound LAN HTTP streams.
class MediaReceiverScreen extends StatefulWidget {
  final String streamUrl;
  final String title;
  final String? encryptedToken;
  final Uri? pcWsUri;
  final String? deviceId;
  final PairingService? pairing;

  const MediaReceiverScreen({
    super.key,
    required this.streamUrl,
    required this.title,
    this.encryptedToken,
    this.pcWsUri,
    this.deviceId,
    this.pairing,
  });

  @override
  State<MediaReceiverScreen> createState() => _MediaReceiverScreenState();
}

class _MediaReceiverScreenState extends State<MediaReceiverScreen> {
  late final Player _player;
  late final VideoController _controller;
  final FocusNode _playerFocus = FocusNode();
  EncryptedCastProxy? _proxy;
  bool _encryptedActive = false;

  @override
  void initState() {
    super.initState();
    _player = Player();
    _controller = VideoController(_player);
    _startPlayback();
  }

  Future<void> _startPlayback() async {
    final token = widget.encryptedToken;
    final wsUri = widget.pcWsUri;
    final devId = widget.deviceId;
    final pairing = widget.pairing;

    if (token != null &&
        token.isNotEmpty &&
        wsUri != null &&
        devId != null &&
        pairing != null) {
      try {
        final proxy = EncryptedCastProxy(
          deviceId: devId,
          pcWsUri: wsUri,
          castToken: token,
          pairing: pairing,
        );
        final localUrl = await proxy.start();
        _proxy = proxy;
        if (mounted) setState(() => _encryptedActive = true);
        await _player.open(Media(localUrl));
        return;
      } catch (_) {
        // Fall back to direct IP-bound LAN stream if proxy setup fails
      }
    }
    await _player.open(Media(widget.streamUrl));
  }

  @override
  void dispose() {
    _playerFocus.dispose();
    _player.dispose();
    _proxy?.dispose();
    super.dispose();
  }

  KeyEventResult _handleKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;

    if (event.logicalKey == LogicalKeyboardKey.select ||
        event.logicalKey == LogicalKeyboardKey.enter ||
        event.logicalKey == LogicalKeyboardKey.mediaPlayPause ||
        event.logicalKey == LogicalKeyboardKey.space) {
      _player.playOrPause();
      return KeyEventResult.handled;
    }

    if (event.logicalKey == LogicalKeyboardKey.escape ||
        event.logicalKey == LogicalKeyboardKey.goBack) {
      Navigator.of(context).pop();
      return KeyEventResult.handled;
    }

    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: Colors.black,
      body: Focus(
        focusNode: _playerFocus,
        autofocus: true,
        onKeyEvent: _handleKey,
        child: Stack(
          children: [
            Center(child: Video(controller: _controller)),
            Positioned(
              top: 24,
              left: 32,
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: Colors.black54,
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (_encryptedActive) ...[
                        const Icon(
                          Icons.lock_rounded,
                          color: Color(0xFF9BE7C4),
                          size: 18,
                        ),
                        const SizedBox(width: 8),
                      ],
                      Text(
                        _encryptedActive
                            ? 'Encrypted AEAD Cast: ${widget.title}'
                            : 'Casting over LAN: ${widget.title}',
                        style: const TextStyle(color: Colors.white, fontSize: 18),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
