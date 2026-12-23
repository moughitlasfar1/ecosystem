import 'dart:async';
import 'dart:convert';
import 'package:web_socket_channel/io.dart';
import 'package:web_socket_channel/web_socket_channel.dart';
import 'protocol.dart';
import 'secure_channel.dart';

/// Low-latency WebSocket client with ChaCha20-Poly1305 AEAD transport encryption,
/// 15s ping keep-alive, and automatic reconnect.
class EcosystemWsClient {
  WebSocketChannel? _channel;
  StreamSubscription? _subscription;
  Timer? _reconnectTimer;
  Uri? _targetUri;
  bool _manualDisconnect = false;
  int _reconnectDelaySec = 2;

  SecureChannelDart? _secureChannel;
  Future<void> _sendChain = Future.value();
  Future<void> _recvChain = Future.value();

  final StreamController<EcosystemMessage> _incomingController =
      StreamController<EcosystemMessage>.broadcast();
  final StreamController<bool> _connectionController =
      StreamController<bool>.broadcast();

  bool _connected = false;
  int _seq = 0;
  DateTime? _lastMessageAt;

  bool get isConnected => _connected;
  bool get isEncrypted => _secureChannel != null;
  Uri? get currentUri => _targetUri;
  DateTime? get lastMessageAt => _lastMessageAt;
  Stream<EcosystemMessage> get incoming => _incomingController.stream;
  Stream<bool> get connectionState => _connectionController.stream;

  void attachSecureChannel(SecureChannelDart channel) {
    _secureChannel = channel;
  }

  void connect(Uri uri) {
    _manualDisconnect = false;
    _targetUri = uri;
    _reconnectDelaySec = 2;
    _openSocket(uri);
  }

  void forceReconnect() {
    final uri = _targetUri;
    if (uri == null) return;
    _manualDisconnect = false;
    _reconnectDelaySec = 2;
    _reconnectTimer?.cancel();
    if (_connected) {
      _connected = false;
      if (!_connectionController.isClosed) _connectionController.add(false);
    }
    _openSocket(uri);
  }

  void _openSocket(Uri uri) {
    _reconnectTimer?.cancel();
    _subscription?.cancel();
    _channel?.sink.close();
    _secureChannel = null;
    _sendChain = Future.value();
    _recvChain = Future.value();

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
          _lastMessageAt = DateTime.now();
          if (!_connected) {
            _connected = true;
            _reconnectDelaySec = 2;
            if (!_connectionController.isClosed) _connectionController.add(true);
          }
          if (raw is String) {
            // Preserve strict AEAD counter ordering across async decrypts
            _recvChain = _recvChain.then((_) => _handleRawFrame(raw));
          }
        },
        onError: (_) => _handleDisconnect(),
        onDone: _handleDisconnect,
      );
    } catch (_) {
      _handleDisconnect();
    }
  }

  Future<void> _handleRawFrame(String raw) async {
    try {
      final decoded = jsonDecode(raw) as Map<String, dynamic>;
      final outer = EcosystemMessage.fromJson(decoded);
      final sec = _secureChannel;
      if (sec != null) {
        if (outer.type != 'encrypted_frame') {
          // Reject any plaintext frame once the encrypted channel is active
          return;
        }
        final counter = (outer.fields['counter'] as num).toInt();
        final ct = outer.fields['ciphertext'] as String;
        final pt = await sec.decryptText(counter, ct);
        final inner = EcosystemMessage.fromJson(jsonDecode(pt) as Map<String, dynamic>);
        if (!_incomingController.isClosed) _incomingController.add(inner);
      } else {
        if (!_incomingController.isClosed) _incomingController.add(outer);
      }
    } catch (_) {}
  }

  void _handleDisconnect() {
    _secureChannel = null;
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

  /// Sends a plaintext handshake frame (used exclusively for `key_exchange`).
  void sendPlaintextHandshake(EcosystemMessage message) {
    if (_channel == null) return;
    try {
      _channel!.sink.add(message.encode());
    } catch (_) {
      _handleDisconnect();
    }
  }

  /// Encrypts and sends an operational or authentication message over the active AEAD channel.
  /// Returns `false` if no authenticated encrypted channel is currently active.
  bool send(EcosystemMessage message) {
    final ch = _channel;
    final sec = _secureChannel;
    if (ch == null || sec == null) return false;
    _sendChain = _sendChain.then((_) async {
      if (_channel != ch || _secureChannel != sec) return;
      try {
        final (counter, ct) = await sec.encryptText(message.encode());
        final wrapped = EcosystemMessage.encryptedFrame(
          deviceId: message.deviceId,
          counter: counter,
          ciphertext: ct,
        );
        ch.sink.add(wrapped.encode());
      } catch (_) {
        _handleDisconnect();
      }
    });
    return true;
  }

  void disconnect() {
    _manualDisconnect = true;
    _secureChannel = null;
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
