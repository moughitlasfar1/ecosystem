import 'dart:convert';
import 'package:uuid/uuid.dart';

const int kProtocolMajor = 1;
const int kProtocolMinor = 1;
const String kAppVersion = '1.9.0';
const String kSupportedProtocolRange = '1.0..1.1';

const List<String> kBaselineV10Caps = ['cast', 'clipboard', 'input'];
const List<String> kDefaultClientCaps = [
  'accessibility_input',
  'audio_stream',
  'camera_capture',
  'camera_stream',
  'cast',
  'clipboard',
  'clipboard_image',
  'desk_companion',
  'display_stream',
  'encrypted_cast',
  'files.v2',
  'find_device',
  'h264_stream',
  'handoff',
  'input',
  'media_control',
  'mic_stream',
  'notifications',
  'quick_actions',
  'storage_browser',
  'telemetry',
  'theme_sync',
  'trust_circle',
  'tv_voice_search',
  'universal_control',
];

class EcosystemErrorCodes {
  static const String protocolVersion = 'E_PROTOCOL_VERSION';
  static const String unsupportedType = 'E_UNSUPPORTED_TYPE';
  static const String badRequest = 'E_BAD_REQUEST';
  static const String forbidden = 'E_FORBIDDEN';
  static const String busy = 'E_BUSY';
  static const String tooLarge = 'E_TOO_LARGE';
}

class ProtocolVersion {
  final int major;
  final int minor;

  const ProtocolVersion(this.major, this.minor);

  static const ProtocolVersion v1_0 = ProtocolVersion(1, 0);
  static const ProtocolVersion current =
      ProtocolVersion(kProtocolMajor, kProtocolMinor);

  bool isCompatibleWith(ProtocolVersion other) => major == other.major;

  Map<String, dynamic> toJson() => {'major': major, 'minor': minor};

  static ProtocolVersion? tryFromJson(dynamic raw) {
    if (raw is! Map) return null;
    final maj = raw['major'];
    final min = raw['minor'];
    if (maj is! num || min is! num) return null;
    return ProtocolVersion(maj.toInt(), min.toInt());
  }
}

/// Canonical JSON string for `(proto, caps)` hashed into handshake signatures.
String canonicalHelloJson(ProtocolVersion proto, List<String> caps) {
  final sorted = caps.toSet().toList()..sort();
  final capsEncoded = jsonEncode(sorted);
  return '{"caps":$capsEncoded,"proto":{"major":${proto.major},"minor":${proto.minor}}}';
}

List<String> intersectCaps(List<String> local, List<String> remote) {
  final remoteSet = remote.toSet();
  final out = local.toSet().where(remoteSet.contains).toList()..sort();
  return out;
}

/// Shared wire protocol models matching `/proto/events.json`, `/proto/error.json`, and `/proto/transfer.json`.
class EcosystemMessage {
  static const _uuid = Uuid();

  final String type;
  final String deviceId;
  final int timestamp;
  final String? id;
  final String? refId;
  final int? seq;
  final Map<String, dynamic> fields;

  const EcosystemMessage({
    required this.type,
    required this.deviceId,
    required this.timestamp,
    this.id,
    this.refId,
    this.seq,
    required this.fields,
  });

  static int nowMs() => DateTime.now().millisecondsSinceEpoch;
  static String newId() => _uuid.v4();

  factory EcosystemMessage.mouseMove(
    String deviceId,
    double dx,
    double dy, {
    String? target,
    int? seq,
  }) =>
      EcosystemMessage(
        type: 'mouse_move',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {
          'dx': dx,
          'dy': dy,
          if (target != null) 'target': target,
        },
      );

  factory EcosystemMessage.mouseClick(
    String deviceId, {
    String button = 'left',
    String state = 'click',
    String? target,
    int? seq,
  }) =>
      EcosystemMessage(
        type: 'mouse_click',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {
          'button': button,
          'state': state,
          if (target != null) 'target': target,
        },
      );

  factory EcosystemMessage.mouseScroll(
    String deviceId,
    double dy, {
    double dx = 0,
    String? target,
    int? seq,
  }) =>
      EcosystemMessage(
        type: 'mouse_scroll',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {
          'dx': dx,
          'dy': dy,
          if (target != null) 'target': target,
        },
      );

  factory EcosystemMessage.textInput(
    String deviceId,
    String text, {
    String? target,
    int? seq,
  }) =>
      EcosystemMessage(
        type: 'text_input',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {
          'text': text,
          if (target != null) 'target': target,
        },
      );

  factory EcosystemMessage.keyAction(
    String deviceId,
    String key, {
    bool longPress = false,
    String? target,
    int? seq,
  }) =>
      EcosystemMessage(
        type: 'key_action',
        deviceId: deviceId,
        timestamp: nowMs(),
        seq: seq,
        fields: {
          'key': key,
          if (longPress) 'long_press': true,
          if (target != null) 'target': target,
        },
      );

  factory EcosystemMessage.clipboardSync(
    String deviceId,
    String payload, {
    String mimeType = 'text/plain',
    String? contentHash,
  }) =>
      EcosystemMessage(
        type: 'clipboard_sync',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'mime_type': mimeType,
          'payload': payload,
          if (contentHash != null) 'content_hash': contentHash,
        },
      );

  factory EcosystemMessage.handoffActivity({
    required String deviceId,
    required String activityType,
    String? url,
    String? title,
    String? text,
    bool autoOpen = false,
    int? positionMs,
    String? target,
  }) =>
      EcosystemMessage(
        type: 'handoff_activity',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'activity_type': activityType,
          if (url != null) 'url': url,
          if (title != null && title.isNotEmpty) 'title': title,
          if (text != null) 'text': text,
          'auto_open': autoOpen,
          if (positionMs != null && positionMs >= 0) 'position_ms': positionMs,
          if (target != null && target.isNotEmpty) 'target': target,
        },
      );

  factory EcosystemMessage.notificationAction({
    required String deviceId,
    required String notificationId,
    required String action,
    String? replyText,
  }) =>
      EcosystemMessage(
        type: 'notification_action',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'notification_id': notificationId,
          'action': action,
          if (replyText != null) 'reply_text': replyText,
        },
      );

  factory EcosystemMessage.mediaControl({
    required String deviceId,
    required String action,
    double? volume,
    int? positionMs,
    String? target,
  }) =>
      EcosystemMessage(
        type: 'media_control',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          if (volume != null) 'volume': volume,
          if (positionMs != null && positionMs >= 0) 'position_ms': positionMs,
          if (target != null) 'target': target,
        },
      );

  factory EcosystemMessage.audioStreamControl({
    required String deviceId,
    required String action,
    int sampleRate = 48000,
    int channels = 2,
    String? target,
  }) =>
      EcosystemMessage(
        type: 'audio_stream_control',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          'sample_rate': sampleRate,
          'channels': channels,
          'encoding': 'pcm_s16le',
          if (target != null) 'target': target,
        },
      );

  factory EcosystemMessage.micStreamControl({
    required String deviceId,
    required String action,
    int sampleRate = 48000,
    int channels = 1,
  }) =>
      EcosystemMessage(
        type: 'mic_stream_control',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          'sample_rate': sampleRate,
          'channels': channels,
          'encoding': 'pcm_s16le',
        },
      );

  factory EcosystemMessage.cameraStreamControl({
    required String deviceId,
    required String action,
    int width = 1280,
    int height = 720,
    int fps = 30,
    String facing = 'back',
  }) =>
      EcosystemMessage(
        type: 'camera_stream_control',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          'width': width,
          'height': height,
          'fps': fps,
          'facing': facing,
          'encoding': 'mjpeg',
        },
      );

  factory EcosystemMessage.displayStreamControl({
    required String deviceId,
    required String action,
    int fps = 10,
    int quality = 72,
  }) =>
      EcosystemMessage(
        type: 'display_stream_control',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          'fps': fps,
          'quality': quality,
        },
      );

  factory EcosystemMessage.streamOpen({
    required String deviceId,
    required String streamKind,
    int? sampleRate,
    int? channels,
    int? width,
    int? height,
    int? fps,
    int? rotation,
    bool? mirror,
    String? token,
  }) =>
      EcosystemMessage(
        type: 'stream_open',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'stream_kind': streamKind,
          if (sampleRate != null) 'sample_rate': sampleRate,
          if (channels != null) 'channels': channels,
          if (width != null) 'width': width,
          if (height != null) 'height': height,
          if (fps != null) 'fps': fps,
          if (rotation != null) 'rotation': rotation,
          if (mirror != null) 'mirror': mirror,
          if (token != null) 'token': token,
        },
      );

  factory EcosystemMessage.deviceTelemetry({
    required String deviceId,
    required String deviceType,
    required int batteryPct,
    required bool charging,
    int? wifiRssi,
    String? wifiSsid,
    int? storageFreeMb,
  }) =>
      EcosystemMessage(
        type: 'device_telemetry',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'device_type': deviceType,
          'battery_pct': batteryPct,
          'charging': charging,
          if (wifiRssi != null) 'wifi_rssi': wifiRssi,
          if (wifiSsid != null) 'wifi_ssid': wifiSsid,
          if (storageFreeMb != null) 'storage_free_mb': storageFreeMb,
        },
      );

  factory EcosystemMessage.findDevice({
    required String deviceId,
    required String action,
    required String target,
    String? message,
  }) =>
      EcosystemMessage(
        type: 'find_device',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          'target': target,
          if (message != null) 'message': message,
        },
      );

  factory EcosystemMessage.cameraCapture({
    required String deviceId,
    required String action,
    String mode = 'photo',
    String? facing,
    String? imageB64,
    String? filename,
  }) =>
      EcosystemMessage(
        type: 'camera_capture',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          'mode': mode,
          if (facing != null) 'facing': facing,
          if (imageB64 != null) 'image_b64': imageB64,
          if (filename != null) 'filename': filename,
        },
      );

  factory EcosystemMessage.remotePointer({
    required String deviceId,
    required String action,
    required String target,
    double? x,
    double? y,
    double? x2,
    double? y2,
    int? durationMs,
    String? key,
    String? text,
  }) =>
      EcosystemMessage(
        type: 'remote_pointer',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          'target': target,
          if (x != null) 'x': x,
          if (y != null) 'y': y,
          if (x2 != null) 'x2': x2,
          if (y2 != null) 'y2': y2,
          if (durationMs != null) 'duration_ms': durationMs,
          if (key != null) 'key': key,
          if (text != null) 'text': text,
        },
      );

  factory EcosystemMessage.deviceQuickAction({
    required String deviceId,
    required String action,
    required String target,
  }) =>
      EcosystemMessage(
        type: 'device_quick_action',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          'target': target,
        },
      );

  factory EcosystemMessage.storageListRequest({
    required String deviceId,
    required String requestId,
    required String folder,
    String action = 'list',
    String? relPath,
    int? limit,
  }) =>
      EcosystemMessage(
        type: 'storage_list_request',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'request_id': requestId,
          'action': action,
          'folder': folder,
          if (relPath != null) 'rel_path': relPath,
          if (limit != null) 'limit': limit,
        },
      );

  factory EcosystemMessage.storageListResponse({
    required String deviceId,
    required String requestId,
    required String folder,
    required List<Map<String, dynamic>> entries,
    String? error,
  }) =>
      EcosystemMessage(
        type: 'storage_list_response',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'request_id': requestId,
          'folder': folder,
          'entries': entries,
          if (error != null) 'error': error,
        },
      );

  factory EcosystemMessage.storageMountControl({
    required String deviceId,
    required String action,
    String? protocol,
  }) =>
      EcosystemMessage(
        type: 'storage_mount_control',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          if (protocol != null) 'protocol': protocol,
        },
      );

  factory EcosystemMessage.storageMountStatus({
    required String deviceId,
    required bool active,
    required String protocol,
    String? host,
    int? port,
    String? username,
    String? token,
    List<String>? roots,
    bool? allFilesGranted,
    String? error,
  }) =>
      EcosystemMessage(
        type: 'storage_mount_status',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'active': active,
          'protocol': protocol,
          if (host != null) 'host': host,
          if (port != null) 'port': port,
          if (username != null) 'username': username,
          if (token != null) 'token': token,
          if (roots != null) 'roots': roots,
          if (allFilesGranted != null) 'all_files_granted': allFilesGranted,
          if (error != null) 'error': error,
        },
      );

  factory EcosystemMessage.trustCircleSync({
    required String deviceId,
    required String circleId,
    required String circlePubkey,
    required List<Map<String, dynamic>> certificates,
    required int crlVersion,
    required List<String> revokedDeviceIds,
    required String crlSignature,
  }) =>
      EcosystemMessage(
        type: 'trust_circle_sync',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'circle_id': circleId,
          'circle_pubkey': circlePubkey,
          'certificates': certificates,
          'crl_version': crlVersion,
          'revoked_device_ids': revokedDeviceIds,
          'crl_signature': crlSignature,
        },
      );

  factory EcosystemMessage.universalControlState({
    required String deviceId,
    required bool active,
    String? edge,
    String? target,
    double? cursorX,
    double? cursorY,
  }) =>
      EcosystemMessage(
        type: 'universal_control_state',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'active': active,
          if (edge != null) 'edge': edge,
          if (target != null) 'target': target,
          if (cursorX != null) 'cursor_x': cursorX,
          if (cursorY != null) 'cursor_y': cursorY,
        },
      );

  factory EcosystemMessage.tvVoiceSearch({
    required String deviceId,
    required String action,
    String? sessionId,
    String? query,
    String? language,
    String? micSource,
    double? rmsDb,
    String? audioPcmB64,
    int? sampleRate,
    String? appHint,
    String? message,
  }) =>
      EcosystemMessage(
        type: 'tv_voice_search',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          if (sessionId != null) 'session_id': sessionId,
          if (query != null) 'query': query,
          if (language != null) 'language': language,
          if (micSource != null) 'mic_source': micSource,
          if (rmsDb != null) 'rms_db': rmsDb,
          if (audioPcmB64 != null) 'audio_pcm_b64': audioPcmB64,
          if (sampleRate != null) 'sample_rate': sampleRate,
          if (appHint != null) 'app_hint': appHint,
          if (message != null) 'message': message,
        },
      );

  factory EcosystemMessage.themeSync({
    required String deviceId,
    required int seed,
    required String mode,
    bool? useDynamicColor,
    String? presetId,
  }) =>
      EcosystemMessage(
        type: 'theme_sync',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'seed': seed,
          'mode': mode,
          if (useDynamicColor != null) 'use_dynamic_color': useDynamicColor,
          if (presetId != null && presetId.isNotEmpty) 'preset_id': presetId,
        },
      );

  factory EcosystemMessage.deskAppsRequest({
    required String deviceId,
    required String requestId,
    bool includeIcons = true,
    int? limit,
  }) =>
      EcosystemMessage(
        type: 'desk_apps_request',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'request_id': requestId,
          'include_icons': includeIcons,
          if (limit != null) 'limit': limit,
        },
      );

  factory EcosystemMessage.deskAppLaunch({
    required String deviceId,
    required String desktopId,
    bool focusIfRunning = true,
  }) =>
      EcosystemMessage(
        type: 'desk_app_launch',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'desktop_id': desktopId,
          'focus_if_running': focusIfRunning,
        },
      );

  factory EcosystemMessage.deskCapture({
    required String deviceId,
    required String action,
    String mode = 'fullscreen',
    bool copyToClipboard = true,
  }) =>
      EcosystemMessage(
        type: 'desk_capture',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
          'mode': mode,
          'copy_to_clipboard': copyToClipboard,
        },
      );

  factory EcosystemMessage.deskPower({
    required String deviceId,
    required String action,
  }) =>
      EcosystemMessage(
        type: 'desk_power',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'action': action,
        },
      );

  factory EcosystemMessage.deskSignature({
    required String deviceId,
    required String format,
    required String dataB64,
    String mode = 'paste',
  }) =>
      EcosystemMessage(
        type: 'desk_signature',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'format': format,
          'data_b64': dataB64,
          'mode': mode,
        },
      );

  factory EcosystemMessage.deskInputHeartbeat({
    required String deviceId,
    required bool active,
    bool releaseAll = false,
  }) =>
      EcosystemMessage(
        type: 'desk_input_heartbeat',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {
          'active': active,
          if (releaseAll) 'release_all': true,
        },
      );

  factory EcosystemMessage.keyExchange({
    required String deviceId,
    required String ephemeralPubkey,
    required String clientNonce,
    ProtocolVersion? proto,
    List<String>? caps,
    String appVersion = kAppVersion,
  }) =>
      EcosystemMessage(
        type: 'key_exchange',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'ephemeral_pubkey': ephemeralPubkey,
          'client_nonce': clientNonce,
          if (proto != null) 'proto': proto.toJson(),
          if (caps != null) 'caps': caps,
          'app_version': appVersion,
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
    Map<String, dynamic>? deviceCert,
  }) =>
      EcosystemMessage(
        type: 'auth_response',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'signature': signature,
          if (deviceCert != null) 'device_cert': deviceCert,
        },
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
        id: newId(),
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
        id: newId(),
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
        id: newId(),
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
    String? target,
  }) =>
      EcosystemMessage(
        type: 'launch_app',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'package_name': packageName,
          if (appName != null) 'app_name': appName,
          if (target != null) 'target': target,
        },
      );

  factory EcosystemMessage.transferOffer({
    required String deviceId,
    required String transferId,
    required String name,
    required int size,
    int chunkSize = 256 * 1024,
    String direction = 'upload',
  }) =>
      EcosystemMessage(
        type: 'transfer_offer',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'transfer_id': transferId,
          'name': name,
          'size': size,
          'chunk_size': chunkSize,
          'direction': direction,
        },
      );

  factory EcosystemMessage.transferAccept({
    required String deviceId,
    required String transferId,
    required int offset,
    String? refId,
  }) =>
      EcosystemMessage(
        type: 'transfer_accept',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        refId: refId,
        fields: {
          'transfer_id': transferId,
          'offset': offset,
        },
      );

  factory EcosystemMessage.transferReject({
    required String deviceId,
    required String transferId,
    required String reason,
    String? refId,
  }) =>
      EcosystemMessage(
        type: 'transfer_reject',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        refId: refId,
        fields: {
          'transfer_id': transferId,
          'reason': reason,
        },
      );

  factory EcosystemMessage.transferOpen({
    required String deviceId,
    required String transferId,
    required String direction,
    required int offset,
  }) =>
      EcosystemMessage(
        type: 'transfer_open',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'transfer_id': transferId,
          'direction': direction,
          'offset': offset,
        },
      );

  factory EcosystemMessage.transferProgress({
    required String deviceId,
    required String transferId,
    required int bytesTransferred,
    required int totalBytes,
  }) =>
      EcosystemMessage(
        type: 'transfer_progress',
        deviceId: deviceId,
        timestamp: nowMs(),
        fields: {
          'transfer_id': transferId,
          'bytes_transferred': bytesTransferred,
          'total_bytes': totalBytes,
        },
      );

  factory EcosystemMessage.transferCancel({
    required String deviceId,
    required String transferId,
    String? reason,
  }) =>
      EcosystemMessage(
        type: 'transfer_cancel',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'transfer_id': transferId,
          if (reason != null) 'reason': reason,
        },
      );

  factory EcosystemMessage.transferDone({
    required String deviceId,
    required String transferId,
    required int totalBytes,
    required String sha256,
  }) =>
      EcosystemMessage(
        type: 'transfer_done',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        fields: {
          'transfer_id': transferId,
          'total_bytes': totalBytes,
          'sha256': sha256,
        },
      );

  factory EcosystemMessage.error({
    required String deviceId,
    required String code,
    required String message,
    String? refId,
    bool retryable = false,
    String? supportedRange,
  }) =>
      EcosystemMessage(
        type: 'error',
        deviceId: deviceId,
        timestamp: nowMs(),
        id: newId(),
        refId: refId,
        fields: {
          'code': code,
          'message': message,
          'retryable': retryable,
          if (supportedRange != null) 'supported_range': supportedRange,
        },
      );

  Map<String, dynamic> toJson() => {
        'type': type,
        'device_id': deviceId,
        'timestamp': timestamp,
        if (id != null) 'id': id,
        if (refId != null) 'ref': refId,
        if (seq != null) 'seq': seq,
        ...fields,
      };

  String encode() => jsonEncode(toJson());

  factory EcosystemMessage.fromJson(Map<String, dynamic> json) {
    final fields = Map<String, dynamic>.from(json)
      ..remove('type')
      ..remove('device_id')
      ..remove('timestamp')
      ..remove('id')
      ..remove('ref')
      ..remove('seq');

    return EcosystemMessage(
      type: json['type'] as String,
      deviceId: json['device_id'] as String,
      timestamp: (json['timestamp'] as num).toInt(),
      id: json['id'] as String?,
      refId: json['ref'] as String?,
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
  final String? appVersion;

  const DiscoveredPeer({
    required this.deviceId,
    required this.name,
    required this.deviceType,
    required this.host,
    required this.port,
    required this.fingerprint,
    this.appVersion,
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
