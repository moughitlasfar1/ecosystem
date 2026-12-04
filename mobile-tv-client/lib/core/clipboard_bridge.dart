import 'dart:async';
import 'dart:convert';
import 'package:flutter/services.dart';
import 'protocol.dart';

/// Bridges Flutter with Android's decentralized `EcosystemClipboardService` & `LocalPeerServer`
/// (24/7 multi-peer background links + direct TV peer server on :8900/:8901).
class PlatformBridge {
  static const MethodChannel _channel = MethodChannel('com.ecosystem.client/platform');

  final StreamController<EcosystemMessage> _localPeerMsgController =
      StreamController<EcosystemMessage>.broadcast();

  Stream<EcosystemMessage> get localPeerMessages => _localPeerMsgController.stream;

  PlatformBridge() {
    _channel.setMethodCallHandler((call) async {
      if (call.method == 'onLocalPeerMessage') {
        final raw = call.arguments as String?;
        if (raw != null && raw.isNotEmpty) {
          try {
            final decoded = jsonDecode(raw) as Map<String, dynamic>;
            if (!_localPeerMsgController.isClosed) {
              _localPeerMsgController.add(EcosystemMessage.fromJson(decoded));
            }
          } catch (_) {}
        }
      }
    });
  }

  Future<bool> isAndroidTv() async {
    try {
      final result = await _channel.invokeMethod<bool>('isAndroidTv');
      return result ?? false;
    } catch (_) {
      return false;
    }
  }

  Future<void> startClipboardService() async {
    try {
      await _channel.invokeMethod('startClipboardService');
    } catch (_) {}
  }

  Future<void> configureBackgroundLink({
    required DiscoveredPeer peer,
    required String deviceId,
    String? role,
  }) async {
    try {
      await _channel.invokeMethod('configureBackgroundLink', {
        'role': role ?? (peer.deviceType == 'tv' ? 'tv' : 'pc'),
        'wsUrl': peer.wsUri.toString(),
        'host': peer.host,
        'port': peer.port,
        'deviceId': deviceId,
        'peerName': peer.name,
      });
    } catch (_) {}
  }

  Future<DiscoveredPeer?> getSavedPeer({String role = 'pc'}) async {
    try {
      final raw = await _channel.invokeMethod<Map>('getSavedPeer', {'role': role});
      if (raw == null) return null;
      final map = Map<String, dynamic>.from(raw);
      final host = map['host'] as String?;
      final port = (map['port'] as num?)?.toInt() ?? 8900;
      final peerName = (map['peerName'] as String?) ??
          (role == 'tv' ? 'Android TV' : 'PC Hub');
      if (host == null || host.isEmpty) return null;
      return DiscoveredPeer(
        deviceId: '$host:$port',
        name: peerName,
        deviceType: role == 'tv' ? 'tv' : 'pc',
        host: host,
        port: port,
        fingerprint: 'saved',
      );
    } catch (_) {
      return null;
    }
  }

  Future<void> applyRemoteClipboard(String text) async {
    try {
      await _channel.invokeMethod('setClipboardText', {'text': text});
    } catch (_) {
      await Clipboard.setData(ClipboardData(text: text));
    }
  }

  Future<bool> isNotificationAccessEnabled() async {
    try {
      return await _channel.invokeMethod<bool>('isNotificationAccessEnabled') ?? false;
    } catch (_) {
      return false;
    }
  }

  Future<void> openNotificationListenerSettings() async {
    try {
      await _channel.invokeMethod('openNotificationListenerSettings');
    } catch (_) {}
  }

  Future<void> requestIgnoreBatteryOptimizations() async {
    try {
      await _channel.invokeMethod('requestIgnoreBatteryOptimizations');
    } catch (_) {}
  }

  Future<Map<String, dynamic>?> pickAndUploadFile({
    required String host,
    required String target,
    int mediaPort = 8901,
  }) async {
    final raw = await _channel.invokeMethod<Map>('pickAndUploadFile', {
      'baseUrl': 'http://$host:$mediaPort',
      'target': target,
    });
    if (raw == null) return null;
    return Map<String, dynamic>.from(raw);
  }

  Future<void> dispose() async {
    await _localPeerMsgController.close();
  }
}
