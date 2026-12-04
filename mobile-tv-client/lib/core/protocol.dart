import 'dart:convert';

/// Shared wire protocol models matching `/proto/events.json`.
class EcosystemMessage {
  final String type;
  final String deviceId;
  final int timestamp;
  final int? seq;
  final Map<String, dynamic> fields;

  const EcosystemMessage({
    required this.type,
    required this.deviceId,
    required this.timestamp,
    this.seq,
    required this.fields,
  });

  static int nowMs() => DateTime.now().millisecondsSinceEpoch;

  factory EcosystemMessage.mouseMove(
    String deviceId,
    double dx,
    double dy, {
    int? seq,
  }) =>
      EcosystemMessage(
        type: 'mouse_move',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {'dx': dx, 'dy': dy},
      );

  factory EcosystemMessage.mouseClick(
    String deviceId, {
    String button = 'left',
    String state = 'click',
    int? seq,
  }) =>
      EcosystemMessage(
        type: 'mouse_click',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {'button': button, 'state': state},
      );

  factory EcosystemMessage.mouseScroll(
    String deviceId,
    double dy, {
    double dx = 0,
    int? seq,
  }) =>
      EcosystemMessage(
        type: 'mouse_scroll',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {'dx': dx, 'dy': dy},
      );

  factory EcosystemMessage.textInput(String deviceId, String text, {int? seq}) =>
      EcosystemMessage(
        type: 'text_input',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {'text': text},
      );

  factory EcosystemMessage.keyAction(String deviceId, String key, {int? seq}) =>
      EcosystemMessage(
        type: 'key_action',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {'key': key},
      );

  factory EcosystemMessage.clipboardSync(
    String deviceId,
    String payload, {
    String mimeType = 'text/plain',
  }) =>
      EcosystemMessage(
        type: 'clipboard_sync',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {'mime_type': mimeType, 'payload': payload},
      );

  factory EcosystemMessage.keyExchange({
    required String deviceId,
    required String ephemeralPubkey,
    required String clientNonce,
  }) =>
      EcosystemMessage(
        type: 'key_exchange',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {
          'ephemeral_pubkey': ephemeralPubkey,
          'client_nonce': clientNonce,
        },
      );

  factory EcosystemMessage.encryptedFrame({
    required String deviceId,
    required int counter,
    required String ciphertext,
  }) =>
      EcosystemMessage(
        type: 'encrypted_frame',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {
          'counter': counter,
          'ciphertext': ciphertext,
        },
      );

  factory EcosystemMessage.authResponse({
    required String deviceId,
    required String signature,
  }) =>
      EcosystemMessage(
        type: 'auth_response',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {'signature': signature},
      );

  factory EcosystemMessage.pairRequest({
    required String deviceId,
    required String pin,
    required String deviceName,
    required String deviceType,
    required String publicKey,
    required String signature,
  }) =>
      EcosystemMessage(
        type: 'pair_request',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {
          'pin': pin,
          'device_name': deviceName,
          'device_type': deviceType,
          'public_key': publicKey,
          'signature': signature,
        },
      );

  factory EcosystemMessage.castIntent({
    required String deviceId,
    required String url,
    required String mediaType,
    required String action,
    String? title,
    int? positionMs,
  }) =>
      EcosystemMessage(
        type: 'cast_intent',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {
          'url': url,
          'media_type': mediaType,
          'action': action,
          if (title != null) 'title': title,
          if (positionMs != null) 'position_ms': positionMs,
        },
      );

  factory EcosystemMessage.notificationMirror({
    required String deviceId,
    required String notificationId,
    required String packageName,
    required String appName,
    required String title,
    required String body,
    String category = 'msg',
    bool dismissed = false,
  }) =>
      EcosystemMessage(
        type: 'notification_mirror',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {
          'notification_id': notificationId,
          'package_name': packageName,
          'app_name': appName,
          'title': title,
          'body': body,
          'category': category,
          'dismissed': dismissed,
        },
      );

  factory EcosystemMessage.launchApp(
    String deviceId,
    String packageName, {
    String? appName,
  }) =>
      EcosystemMessage(
        type: 'launch_app',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {
          'package_name': packageName,
          if (appName != null) 'app_name': appName,
        },
      );

  Map<String, dynamic> toJson() => {
        'type': type,
        'device_id': deviceId,
        'timestamp': timestamp,
        if (seq != null) 'seq': seq,
        ...fields,
      };

  String encode() => jsonEncode(toJson());

  factory EcosystemMessage.fromJson(Map<String, dynamic> json) {
    final fields = Map<String, dynamic>.from(json)
      ..remove('type')
      ..remove('device_id')
      ..remove('timestamp')
      ..remove('seq');

    return EcosystemMessage(
      type: json['type'] as String,
      deviceId: json['device_id'] as String,
      timestamp: (json['timestamp'] as num).toInt(),
      seq: (json['seq'] as num?)?.toInt(),
      fields: fields,
    );
  }
}

class DiscoveredPeer {
  final String deviceId;
  final String name;
  final String deviceType;
  final String host;
  final int port;
  final String fingerprint;

  const DiscoveredPeer({
    required this.deviceId,
    required this.name,
    required this.deviceType,
    required this.host,
    required this.port,
    required this.fingerprint,
  });

  Uri get wsUri => Uri.parse('ws://$host:$port');
}

/// Parsed payload from QR code or copy/paste `ecosystem://pair?host=...&port=8900&pin=123456...`.
class PairingQrPayload {
  final DiscoveredPeer peer;
  final String pin;

  const PairingQrPayload({required this.peer, required this.pin});

  static PairingQrPayload? tryParse(String raw) {
    final uri = Uri.tryParse(raw.trim());
    if (uri == null || uri.scheme != 'ecosystem' || uri.host != 'pair') {
      return null;
    }
    final host = uri.queryParameters['host'];
    final port = int.tryParse(uri.queryParameters['port'] ?? '8900') ?? 8900;
    final pin = uri.queryParameters['pin'] ?? '';
    if (host == null || host.isEmpty || pin.length != 6) return null;

    return PairingQrPayload(
      peer: DiscoveredPeer(
        deviceId: uri.queryParameters['id'] ?? '$host:$port',
        name: uri.queryParameters['name'] ?? 'Manual Peer ($host)',
        deviceType: uri.queryParameters['type'] ?? 'pc',
        host: host,
        port: port,
        fingerprint: uri.queryParameters['fp'] ?? 'manual',
      ),
      pin: pin,
    );
  }
}
