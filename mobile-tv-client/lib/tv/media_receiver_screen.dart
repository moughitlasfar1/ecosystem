import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';
import 'package:media_kit_video/media_kit_video.dart';

/// Embedded Android TV LAN media player backed by `media_kit` (ExoPlayer/libmpv).
/// Controlled via TV D-Pad keys or incoming `cast_intent` WebSocket commands.
class MediaReceiverScreen extends StatefulWidget {
  final String streamUrl;
  final String title;

  const MediaReceiverScreen({
    super.key,
    required this.streamUrl,
    required this.title,
  });

  @override
  State<MediaReceiverScreen> createState() => _MediaReceiverScreenState();
}

class _MediaReceiverScreenState extends State<MediaReceiverScreen> {
  late final Player _player;
  late final VideoController _controller;
  final FocusNode _playerFocus = FocusNode();

  @override
  void initState() {
    super.initState();
    _player = Player();
    _controller = VideoController(_player);
    _player.open(Media(widget.streamUrl));
  }

  @override
  void dispose() {
    _playerFocus.dispose();
    _player.dispose();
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
                  borderRadius: BorderRadius.circular(10),
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
                  child: Text(
                    'Casting over LAN: ${widget.title}',
                    style: const TextStyle(color: Colors.white, fontSize: 18),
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
