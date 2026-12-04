import 'dart:async';
import 'dart:convert';
import 'package:web_socket_channel/io.dart';
import 'package:web_socket_channel/web_socket_channel.dart';
import 'protocol.dart';

/// Low-latency WebSocket client with 15s ping keep-alive and automatic reconnect.
class EcosystemWsClient {
  WebSocketChannel? _channel;
  StreamSubscription? _subscription;
  Timer? _reconnectTimer;
  Uri? _targetUri;
  bool _manualDisconnect = false;
  int _reconnectDelaySec = 2;

  final StreamController<EcosystemMessage> _incomingController =
      StreamController<EcosystemMessage>.broadcast();
  final StreamController<bool> _connectionController =
      StreamController<bool>.broadcast();

  bool _connected = false;
  int _seq = 0;

  bool get isConnected => _connected;
  Uri? get currentUri => _targetUri;
  Stream<EcosystemMessage> get incoming => _incomingController.stream;
  Stream<bool> get connectionState => _connectionController.stream;

  void connect(Uri uri) {
    _manualDisconnect = false;
    _targetUri = uri;
    _reconnectDelaySec = 2;
    _openSocket(uri);
  }

  void _openSocket(Uri uri) {
    _reconnectTimer?.cancel();
    _subscription?.cancel();
    _channel?.sink.close();

    try {
      final channel = IOWebSocketChannel.connect(
        uri,
        pingInterval: const Duration(seconds: 15),
        connectTimeout: const Duration(seconds: 5),
      );
      _channel = channel;

      channel.ready.then((_) {
        if (_channel != channel) return;
        _connected = true;
        _reconnectDelaySec = 2;
        if (!_connectionController.isClosed) _connectionController.add(true);
      }).catchError((_) {
        if (_channel != channel) return;
        _handleDisconnect();
      });

      _subscription = channel.stream.listen(
        (raw) {
          if (!_connected) {
            _connected = true;
            _reconnectDelaySec = 2;
            if (!_connectionController.isClosed) _connectionController.add(true);
          }
          if (raw is String) {
            try {
              final decoded = jsonDecode(raw) as Map<String, dynamic>;
              if (!_incomingController.isClosed) {
                _incomingController.add(EcosystemMessage.fromJson(decoded));
              }
            } catch (_) {}
          }
        },
        onError: (_) => _handleDisconnect(),
        onDone: _handleDisconnect,
      );
    } catch (_) {
      _handleDisconnect();
    }
  }

  void _handleDisconnect() {
    if (_connected) {
      _connected = false;
      if (!_connectionController.isClosed) _connectionController.add(false);
    }
    if (_manualDisconnect || _targetUri == null) return;
    _reconnectTimer?.cancel();
    final delay = _reconnectDelaySec;
    _reconnectDelaySec = (_reconnectDelaySec * 2).clamp(2, 12);
    _reconnectTimer = Timer(Duration(seconds: delay), () {
      if (!_manualDisconnect && _targetUri != null) {
        _openSocket(_targetUri!);
      }
    });
  }

  int nextSeq() => ++_seq;

  void send(EcosystemMessage message) {
    if (_channel == null) return;
    try {
      _channel!.sink.add(message.encode());
    } catch (_) {
      _handleDisconnect();
    }
  }

  void disconnect() {
    _manualDisconnect = true;
    _reconnectTimer?.cancel();
    _subscription?.cancel();
    _subscription = null;
    _channel?.sink.close();
    _channel = null;
    if (_connected) {
      _connected = false;
      if (!_connectionController.isClosed) _connectionController.add(false);
    }
  }

  Future<void> dispose() async {
    disconnect();
    await _incomingController.close();
    await _connectionController.close();
  }
}
