import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../core/encrypted_cast_proxy.dart';
import '../core/pairing_service.dart';

/// Data payload for a single cast image slide shown on Android TV.
class ImageSlideData {
  final String streamUrl;
  final String title;
  final String? encryptedToken;
  final int revision;

  const ImageSlideData({
    required this.streamUrl,
    required this.title,
    this.encryptedToken,
    required this.revision,
  });
}

/// Controller reused across consecutive `cast_intent` image slides so the TV
/// updates a single route instead of stacking new routes per photo.
class ImageSlideshowController extends ChangeNotifier {
  ImageSlideData _slide;
  bool _closed = false;

  ImageSlideshowController(this._slide);

  ImageSlideData get slide => _slide;
  bool get closed => _closed;

  void updateSlide(ImageSlideData next) {
    if (_closed) return;
    _slide = next;
    notifyListeners();
  }

  void requestStop() {
    if (_closed) return;
    _closed = true;
    notifyListeners();
  }
}

/// Lightweight Android TV image & slideshow receiver backed by pure Flutter
/// `Image.network` + `FadeTransition` (no `media_kit` / `Video` widget).
class ImageSlideshowScreen extends StatefulWidget {
  final ImageSlideshowController controller;
  final Uri? pcWsUri;
  final String? deviceId;
  final PairingService? pairing;

  const ImageSlideshowScreen({
    super.key,
    required this.controller,
    this.pcWsUri,
    this.deviceId,
    this.pairing,
  });

  @override
  State<ImageSlideshowScreen> createState() => _ImageSlideshowScreenState();
}

class _ImageSlideshowScreenState extends State<ImageSlideshowScreen> {
  final FocusNode _focusNode = FocusNode();
  EncryptedCastProxy? _proxy;
  String? _resolvedUrl;
  bool _encryptedActive = false;
  bool _loading = true;
  bool _failed = false;
  bool _showOverlay = true;
  Timer? _overlayTimer;
  int _activeRevision = -1;
  bool _didPop = false;
  bool _triedDirectFallback = false;

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_onControllerUpdate);
    _applySlide(widget.controller.slide);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onControllerUpdate);
    _overlayTimer?.cancel();
    _proxy?.dispose();
    _focusNode.dispose();
    super.dispose();
  }

  void _onControllerUpdate() {
    if (!mounted) return;
    if (widget.controller.closed) {
      if (!_didPop) {
        _didPop = true;
        Navigator.of(context).maybePop();
      }
      return;
    }
    _applySlide(widget.controller.slide);
  }

  void _bumpOverlay() {
    _overlayTimer?.cancel();
    if (mounted && !_showOverlay) {
      setState(() => _showOverlay = true);
    }
    _overlayTimer = Timer(const Duration(seconds: 4), () {
      if (mounted) {
        setState(() => _showOverlay = false);
      }
    });
  }

  Future<void> _applySlide(ImageSlideData slide) async {
    if (slide.revision == _activeRevision) return;
    _activeRevision = slide.revision;
    _triedDirectFallback = false;
    _bumpOverlay();

    final prevProxy = _proxy;
    _proxy = null;
    if (mounted) {
      setState(() {
        _loading = true;
        _failed = false;
      });
    }

    String nextUrl = slide.streamUrl;
    bool encrypted = false;
    final token = slide.encryptedToken;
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
        if (!mounted || slide.revision != _activeRevision) {
          proxy.dispose();
          prevProxy?.dispose();
          return;
        }
        _proxy = proxy;
        nextUrl = localUrl;
        encrypted = true;
      } catch (_) {
        // Fall back to direct IP-bound LAN stream URL.
      }
    }

    prevProxy?.dispose();
    if (!mounted || slide.revision != _activeRevision) return;
    setState(() {
      _resolvedUrl = nextUrl;
      _encryptedActive = encrypted;
      _loading = false;
    });
  }

  KeyEventResult _handleKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;

    if (event.logicalKey == LogicalKeyboardKey.escape ||
        event.logicalKey == LogicalKeyboardKey.goBack ||
        event.logicalKey == LogicalKeyboardKey.mediaStop) {
      if (!_didPop) {
        _didPop = true;
        Navigator.of(context).maybePop();
      }
      return KeyEventResult.handled;
    }

    _bumpOverlay();
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final slide = widget.controller.slide;
    final url = _resolvedUrl;

    return Scaffold(
      backgroundColor: Colors.black,
      body: Focus(
        focusNode: _focusNode,
        autofocus: true,
        onKeyEvent: _handleKey,
        child: Stack(
          fit: StackFit.expand,
          children: [
            Center(
              child: AnimatedSwitcher(
                duration: const Duration(milliseconds: 320),
                switchInCurve: Curves.easeOut,
                switchOutCurve: Curves.easeIn,
                transitionBuilder: (child, animation) =>
                    FadeTransition(opacity: animation, child: child),
                child: url == null || _loading
                    ? const SizedBox(
                        key: ValueKey('loading'),
                        width: 48,
                        height: 48,
                        child: CircularProgressIndicator(color: Colors.white70),
                      )
                    : _failed
                        ? Column(
                            key: ValueKey('error-${slide.revision}'),
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              const Icon(Icons.broken_image_outlined,
                                  color: Colors.white54, size: 64),
                              const SizedBox(height: 12),
                              Text(
                                'Could not load ${slide.title}',
                                style: const TextStyle(
                                    color: Colors.white70, fontSize: 18),
                              ),
                            ],
                          )
                        : Image.network(
                            url,
                            key: ValueKey('img-${slide.revision}-$url'),
                            fit: BoxFit.contain,
                            width: double.infinity,
                            height: double.infinity,
                            gaplessPlayback: true,
                            frameBuilder: (ctx, child, frame, wasSync) {
                              if (wasSync || frame != null) return child;
                              return child;
                            },
                            errorBuilder: (ctx, err, stack) {
                              if (_encryptedActive &&
                                  !_triedDirectFallback &&
                                  url != slide.streamUrl) {
                                _triedDirectFallback = true;
                                WidgetsBinding.instance.addPostFrameCallback((_) {
                                  if (!mounted ||
                                      slide.revision != _activeRevision) {
                                    return;
                                  }
                                  setState(() {
                                    _encryptedActive = false;
                                    _resolvedUrl = slide.streamUrl;
                                  });
                                });
                                return const SizedBox.shrink();
                              }
                              WidgetsBinding.instance.addPostFrameCallback((_) {
                                if (!mounted || slide.revision != _activeRevision) {
                                  return;
                                }
                                if (!_failed) setState(() => _failed = true);
                              });
                              return const SizedBox.shrink();
                            },
                          ),
              ),
            ),
            AnimatedOpacity(
              duration: const Duration(milliseconds: 220),
              opacity: _showOverlay ? 1.0 : 0.0,
              child: Align(
                alignment: Alignment.topLeft,
                child: Padding(
                  padding: const EdgeInsets.only(top: 24, left: 32, right: 32),
                  child: Container(
                    padding: const EdgeInsets.symmetric(
                        horizontal: 18, vertical: 10),
                    decoration: BoxDecoration(
                      color: const Color(0xCC101218),
                      borderRadius: BorderRadius.circular(999),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        const Icon(Icons.photo_outlined,
                            color: Colors.white, size: 18),
                        const SizedBox(width: 10),
                        Flexible(
                          child: Text(
                            slide.title,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(
                              color: Colors.white,
                              fontSize: 16,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                        const SizedBox(width: 10),
                        Text(
                          _encryptedActive ? 'Encrypted LAN' : 'LAN Cast',
                          style: const TextStyle(
                            color: Colors.white60,
                            fontSize: 12,
                          ),
                        ),
                      ],
                    ),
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
