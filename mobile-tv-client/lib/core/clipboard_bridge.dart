import 'dart:async';
import 'dart:convert';
import 'package:flutter/services.dart';
import 'protocol.dart';

/// Bridges Flutter with Android's authenticated `EcosystemClipboardService`, `LocalPeerServer`,
/// Share Sheet staging cache, and per-app notification privacy filter.
class PlatformBridge {
  static const MethodChannel _channel = MethodChannel('com.ecosystem.client/platform');

  final StreamController<EcosystemMessage> _localPeerMsgController =
      StreamController<EcosystemMessage>.broadcast();
  final StreamController<List<String>> _sharedFilesController =
      StreamController<List<String>>.broadcast();
  final StreamController<Map<String, dynamic>> _sharedFilesBatchController =
      StreamController<Map<String, dynamic>>.broadcast();
  final StreamController<Map<String, String>> _sharedTextController =
      StreamController<Map<String, String>>.broadcast();
  final StreamController<String> _launchActionController =
      StreamController<String>.broadcast();
  final StreamController<Map<String, dynamic>> _voiceEventController =
      StreamController<Map<String, dynamic>>.broadcast();
  final StreamController<Map<String, dynamic>> _nativeControlActionController =
      StreamController<Map<String, dynamic>>.broadcast();
  final StreamController<Map<String, dynamic>> _pairHubController =
      StreamController<Map<String, dynamic>>.broadcast();

  Stream<EcosystemMessage> get localPeerMessages => _localPeerMsgController.stream;
  Stream<List<String>> get sharedFilesStream => _sharedFilesController.stream;
  Stream<Map<String, dynamic>> get sharedFilesBatchStream =>
      _sharedFilesBatchController.stream;
  Stream<Map<String, String>> get sharedTextStream => _sharedTextController.stream;
  Stream<String> get launchActionStream => _launchActionController.stream;
  Stream<Map<String, dynamic>> get voiceEventStream => _voiceEventController.stream;
  Stream<Map<String, dynamic>> get nativeControlActionStream =>
      _nativeControlActionController.stream;
  Stream<Map<String, dynamic>> get pairHubStream => _pairHubController.stream;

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
      } else if (call.method == 'onSharedFiles') {
        final args = call.arguments;
        if (args is Map) {
          final paths = (args['paths'] as List?)?.cast<String>() ?? const [];
          final target = (args['target'] as String?) ?? '';
          if (paths.isNotEmpty) {
            if (!_sharedFilesBatchController.isClosed) {
              _sharedFilesBatchController.add({'paths': paths, 'target': target});
            }
            if (!_sharedFilesController.isClosed) {
              _sharedFilesController.add(paths);
            }
          }
        } else {
          final list = (args as List?)?.cast<String>() ?? const [];
          if (list.isNotEmpty) {
            if (!_sharedFilesBatchController.isClosed) {
              _sharedFilesBatchController.add({'paths': list, 'target': ''});
            }
            if (!_sharedFilesController.isClosed) {
              _sharedFilesController.add(list);
            }
          }
        }
      } else if (call.method == 'onSharedText') {
        final raw = call.arguments as Map?;
        if (raw != null && !_sharedTextController.isClosed) {
          final map = raw.map((k, v) => MapEntry(k.toString(), v.toString()));
          _sharedTextController.add(map);
        }
      } else if (call.method == 'onLaunchAction') {
        final act = call.arguments as String?;
        if (act != null && act.isNotEmpty && !_launchActionController.isClosed) {
          _launchActionController.add(act);
        }
      } else if (call.method == 'onVoiceEvent') {
        final raw = call.arguments as Map?;
        if (raw != null && !_voiceEventController.isClosed) {
          final map = raw.map((k, v) => MapEntry(k.toString(), v));
          _voiceEventController.add(map);
        }
      } else if (call.method == 'onNativeControlAction') {
        final raw = call.arguments as Map?;
        if (raw != null && !_nativeControlActionController.isClosed) {
          final map = raw.map((k, v) => MapEntry(k.toString(), v));
          _nativeControlActionController.add(map);
        }
      } else if (call.method == 'onPairHubIntent') {
        final raw = call.arguments as Map?;
        if (raw != null && !_pairHubController.isClosed) {
          final map = raw.map((k, v) => MapEntry(k.toString(), v));
          _pairHubController.add(map);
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

  Future<void> startClipboardService({
    String? deviceId,
    String? privateSeedB64,
  }) async {
    try {
      await _channel.invokeMethod('startClipboardService', {
        if (deviceId != null) 'deviceId': deviceId,
        if (privateSeedB64 != null) 'privateSeedB64': privateSeedB64,
      });
    } catch (_) {}
  }

  Future<Map<String, dynamic>?> getLocalServerInfo() async {
    try {
      final raw = await _channel.invokeMethod<Map>('getLocalServerInfo');
      if (raw == null) return null;
      return Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<String?> enableLocalPairing() async {
    try {
      return await _channel.invokeMethod<String>('enableLocalPairing');
    } catch (_) {
      return null;
    }
  }

  Future<void> disableLocalPairing() async {
    try {
      await _channel.invokeMethod('disableLocalPairing');
    } catch (_) {}
  }

  Future<String?> rotateLocalPin() async {
    try {
      return await _channel.invokeMethod<String>('rotateLocalPin');
    } catch (_) {
      return null;
    }
  }

  Future<void> savePinnedServerKey(String serverDeviceId, String serverPublicKey) async {
    try {
      await _channel.invokeMethod('savePinnedServerKey', {
        'serverDeviceId': serverDeviceId,
        'serverPublicKey': serverPublicKey,
      });
    } catch (_) {}
  }

  Future<void> configureBackgroundLink({
    required DiscoveredPeer peer,
    required String deviceId,
    String? privateSeedB64,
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
        if (privateSeedB64 != null) 'privateSeedB64': privateSeedB64,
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

  Future<void> setNotificationPackageAllowed(String packageName, bool allow) async {
    try {
      await _channel.invokeMethod('setNotificationPackageAllowed', {
        'packageName': packageName,
        'allow': allow,
      });
    } catch (_) {}
  }

  Future<void> requestIgnoreBatteryOptimizations() async {
    try {
      await _channel.invokeMethod('requestIgnoreBatteryOptimizations');
    } catch (_) {}
  }

  Future<bool> isIgnoringBatteryOptimizations() async {
    try {
      return await _channel
              .invokeMethod<bool>('isIgnoringBatteryOptimizations') ??
          true;
    } catch (_) {
      return true;
    }
  }

  Future<bool> isPostNotificationsGranted() async {
    try {
      return await _channel.invokeMethod<bool>('isPostNotificationsGranted') ??
          true;
    } catch (_) {
      return true;
    }
  }

  Future<bool> requestPostNotificationsPermission() async {
    try {
      return await _channel
              .invokeMethod<bool>('requestPostNotificationsPermission') ??
          false;
    } catch (_) {
      return false;
    }
  }

  /// Opens the system document picker and stages the selected file in `cacheDir/shared_inbox/`
  /// so Dart's AEAD-encrypted `TransferService` (`files.v2`) can stream it directly over `:8900`.
  Future<Map<String, dynamic>?> pickFileToCache() async {
    final raw = await _channel.invokeMethod<Map>('pickFileToCache');
    if (raw == null) return null;
    return Map<String, dynamic>.from(raw);
  }

  Future<List<String>> consumePendingSharedFiles() async {
    final batch = await consumePendingSharedFilesBatch();
    return (batch['paths'] as List?)?.cast<String>() ?? const [];
  }

  Future<Map<String, dynamic>> consumePendingSharedFilesBatch() async {
    try {
      final raw = await _channel.invokeMethod('consumePendingSharedFiles');
      if (raw is Map) {
        return {
          'paths': (raw['paths'] as List?)?.cast<String>() ?? const <String>[],
          'target': (raw['target'] as String?) ?? '',
        };
      }
      final list = (raw as List?)?.cast<String>() ?? const <String>[];
      return {'paths': list, 'target': ''};
    } catch (_) {
      return {'paths': const <String>[], 'target': ''};
    }
  }

  Future<List<Map<String, String>>> consumePendingSharedText() async {
    try {
      final raw = await _channel.invokeMethod<List>('consumePendingSharedText');
      if (raw == null) return const [];
      return raw
          .whereType<Map>()
          .map((m) => m.map((k, v) => MapEntry(k.toString(), v.toString())))
          .toList();
    } catch (_) {
      return const [];
    }
  }

  Future<void> deleteCachedShareFile(String path) async {
    try {
      await _channel.invokeMethod('deleteCachedShareFile', {'path': path});
    } catch (_) {}
  }

  Future<String?> saveFileToDownloads({
    required String sourcePath,
    required String fileName,
    String? mimeType,
  }) async {
    try {
      return await _channel.invokeMethod<String>('saveFileToDownloads', {
        'sourcePath': sourcePath,
        'fileName': fileName,
        if (mimeType != null) 'mimeType': mimeType,
      });
    } catch (_) {
      return null;
    }
  }

  Future<bool> startContinuityCamera({
    String facing = 'back',
    int width = 1280,
    int height = 720,
    int fps = 30,
  }) async {
    try {
      return await _channel.invokeMethod<bool>(
            'startContinuityCamera',
            {
              'facing': facing,
              'width': width,
              'height': height,
              'fps': fps,
            },
          ) ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<Map<String, dynamic>?> getContinuityCameraStatus() async {
    try {
      final raw = await _channel.invokeMethod<Map>('getContinuityCameraStatus');
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<void> stopContinuityCamera() async {
    try {
      await _channel.invokeMethod('stopContinuityCamera');
    } catch (_) {}
  }

  Future<void> switchCameraLens() async {
    try {
      await _channel.invokeMethod('switchCameraLens');
    } catch (_) {}
  }

  Future<bool> startAudioReceive() async {
    try {
      return await _channel.invokeMethod<bool>('startAudioReceive') ?? false;
    } catch (_) {
      return false;
    }
  }

  Future<void> stopAudioReceive() async {
    try {
      await _channel.invokeMethod('stopAudioReceive');
    } catch (_) {}
  }

  Future<bool> startContinuityMic() async {
    try {
      return await _channel.invokeMethod<bool>('startContinuityMic') ?? false;
    } catch (_) {
      return false;
    }
  }

  Future<Map<String, dynamic>?> getContinuityMicStatus() async {
    try {
      final raw = await _channel.invokeMethod<Map>('getContinuityMicStatus');
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<void> stopContinuityMic() async {
    try {
      await _channel.invokeMethod('stopContinuityMic');
    } catch (_) {}
  }

  Future<void> startFindDeviceAlarm({String? message}) async {
    try {
      await _channel.invokeMethod('startFindDeviceAlarm', {
        if (message != null) 'message': message,
      });
    } catch (_) {}
  }

  Future<void> stopFindDeviceAlarm() async {
    try {
      await _channel.invokeMethod('stopFindDeviceAlarm');
    } catch (_) {}
  }

  Future<bool> capturePhotoToPc({
    String mode = 'photo',
    String facing = 'back',
  }) async {
    try {
      return await _channel.invokeMethod<bool>('capturePhotoToPc', {
            'mode': mode,
            'facing': facing,
          }) ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<bool> isAccessibilityEnabled() async {
    try {
      return await _channel.invokeMethod<bool>('isAccessibilityEnabled') ?? false;
    } catch (_) {
      return false;
    }
  }

  Future<bool> disableAccessibilityService() async {
    try {
      return await _channel.invokeMethod<bool>('disableAccessibilityService') ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<bool> getUniversalControlEnabled() async {
    try {
      return await _channel.invokeMethod<bool>('getUniversalControlEnabled') ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<bool> setUniversalControlEnabled(bool enabled) async {
    try {
      return await _channel.invokeMethod<bool>(
            'setUniversalControlEnabled',
            {'enabled': enabled},
          ) ??
          enabled;
    } catch (_) {
      return false;
    }
  }

  Future<void> setActiveRemoteTarget(String target) async {
    try {
      await _channel.invokeMethod('setActiveRemoteTarget', {'target': target});
    } catch (_) {}
  }

  Future<bool> sendNativeRemoteMessage(
    String targetRole,
    Map<String, dynamic> message,
  ) async {
    try {
      return await _channel.invokeMethod<bool>('sendNativeRemoteMessage', {
            'targetRole': targetRole,
            'messageJson': jsonEncode(message),
          }) ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<Map<String, bool>> getNativePeerStatus() async {
    try {
      final raw = await _channel.invokeMethod<Map>('getNativePeerStatus');
      if (raw == null) return const {};
      return raw.map(
        (k, v) => MapEntry(k.toString(), v == true),
      );
    } catch (_) {
      return const {};
    }
  }

  Future<void> ensureNativePeersConnected() async {
    try {
      await _channel.invokeMethod('ensureNativePeersConnected');
    } catch (_) {}
  }

  Future<Map<String, dynamic>?> adjustLocalVolume(int direction) async {
    try {
      final raw = await _channel.invokeMethod<Map>(
        'adjustLocalVolume',
        {'direction': direction},
      );
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> getLocalVolume() async {
    try {
      final raw = await _channel.invokeMethod<Map>('getLocalVolume');
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<void> updateRemoteMediaSession(
    Map<String, dynamic> media, {
    required String target,
  }) async {
    try {
      await _channel.invokeMethod('updateRemoteMediaSession', {
        'target': target,
        'player': (media['player'] as String?) ?? '',
        'status': (media['status'] as String?) ?? 'stopped',
        'title': (media['title'] as String?) ?? '',
        'artist': (media['artist'] as String?) ?? '',
        'volume': (media['volume'] as num?)?.toDouble(),
        'muted': media['muted'] == true,
        'positionMs': (media['position_ms'] as num?)?.toInt() ?? 0,
      });
    } catch (_) {}
  }

  Future<bool> isPhoneStatePermissionGranted() async {
    try {
      return await _channel
              .invokeMethod<bool>('isPhoneStatePermissionGranted') ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<bool> requestPhoneStatePermission() async {
    try {
      return await _channel.invokeMethod<bool>('requestPhoneStatePermission') ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<void> openAccessibilitySettings() async {
    try {
      await _channel.invokeMethod('openAccessibilitySettings');
    } catch (_) {}
  }

  Future<bool> openWebUrl(String url) async {
    try {
      return await _channel.invokeMethod<bool>('openWebUrl', {'url': url}) ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<String?> stageStorageFile(String folder, String relPath) async {
    try {
      return await _channel.invokeMethod<String>('stageStorageFile', {
        'folder': folder,
        'relPath': relPath,
      });
    } catch (_) {
      return null;
    }
  }

  Future<bool> isAllFilesAccessGranted() async {
    try {
      return await _channel.invokeMethod<bool>('isAllFilesAccessGranted') ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<void> requestAllFilesAccess() async {
    try {
      await _channel.invokeMethod('requestAllFilesAccess');
    } catch (_) {}
  }

  Future<Map<String, dynamic>?> startPhoneFileShare() async {
    try {
      final raw = await _channel.invokeMethod<Map>('startPhoneFileShare');
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> stopPhoneFileShare() async {
    try {
      final raw = await _channel.invokeMethod<Map>('stopPhoneFileShare');
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> getPhoneFileShareStatus() async {
    try {
      final raw = await _channel.invokeMethod<Map>('getPhoneFileShareStatus');
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<String?> consumePendingLaunchAction() async {
    try {
      return await _channel.invokeMethod<String>('consumePendingLaunchAction');
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> consumePendingPairHub() async {
    try {
      final raw = await _channel.invokeMethod<Map>('consumePendingPairHub');
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> getAutomationSettings() async {
    try {
      final raw = await _channel.invokeMethod<Map>('getAutomationSettings');
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> setTrustedWifiOnly(bool enabled) async {
    try {
      final raw = await _channel.invokeMethod<Map>(
        'setTrustedWifiOnly',
        {'enabled': enabled},
      );
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> addTrustedWifiSsid(String ssid) async {
    try {
      final raw = await _channel.invokeMethod<Map>(
        'addTrustedWifiSsid',
        {'ssid': ssid},
      );
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> removeTrustedWifiSsid(String ssid) async {
    try {
      final raw = await _channel.invokeMethod<Map>(
        'removeTrustedWifiSsid',
        {'ssid': ssid},
      );
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<void> setLastActiveTab(int tab) async {
    try {
      await _channel.invokeMethod('setLastActiveTab', {'tab': tab});
    } catch (_) {}
  }

  Future<int> getLastActiveTab() async {
    try {
      return await _channel.invokeMethod<int>('getLastActiveTab') ?? 0;
    } catch (_) {
      return 0;
    }
  }

  Future<bool> startTvVoiceListening({
    required String sessionId,
    String? language,
  }) async {
    try {
      return await _channel.invokeMethod<bool>('startTvVoiceListening', {
            'sessionId': sessionId,
            if (language != null) 'language': language,
          }) ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<void> stopTvVoiceListening() async {
    try {
      await _channel.invokeMethod('stopTvVoiceListening');
    } catch (_) {}
  }

  Future<Map<String, dynamic>?> transcribePcmForTvVoice({
    required String sessionId,
    required String pcmB64,
    int sampleRate = 16000,
    String? language,
  }) async {
    try {
      final raw = await _channel.invokeMethod<Map>('transcribePcmForTvVoice', {
        'sessionId': sessionId,
        'pcmB64': pcmB64,
        'sampleRate': sampleRate,
        if (language != null) 'language': language,
      });
      return raw == null ? null : Map<String, dynamic>.from(raw);
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>?> getMyDeviceCertificate(String deviceId) async {
    try {
      final raw = await _channel.invokeMethod<String>(
        'getMyDeviceCertificate',
        {'deviceId': deviceId},
      );
      if (raw == null || raw.isEmpty) return null;
      return Map<String, dynamic>.from(jsonDecode(raw) as Map);
    } catch (_) {
      return null;
    }
  }

  Future<List<String>?> applyTrustCircleSync(Map<String, dynamic> payload) async {
    try {
      final raw = await _channel.invokeMethod<List>(
        'applyTrustCircleSync',
        {'payloadJson': jsonEncode(payload)},
      );
      return raw?.map((e) => e.toString()).toList();
    } catch (_) {
      return null;
    }
  }

  Future<bool> verifyServerCertificate(
    String serverDeviceId,
    String serverPubkey,
    Map<String, dynamic> deviceCert,
  ) async {
    try {
      return await _channel.invokeMethod<bool>('verifyServerCertificate', {
            'serverDeviceId': serverDeviceId,
            'serverPubkey': serverPubkey,
            'certJson': jsonEncode(deviceCert),
          }) ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<bool> isCircleRevoked(String deviceId) async {
    try {
      return await _channel.invokeMethod<bool>(
            'isCircleRevoked',
            {'deviceId': deviceId},
          ) ??
          false;
    } catch (_) {
      return false;
    }
  }

  Future<void> dispose() async {
    await _localPeerMsgController.close();
    await _sharedFilesController.close();
    await _sharedFilesBatchController.close();
    await _sharedTextController.close();
    await _launchActionController.close();
    await _voiceEventController.close();
    await _nativeControlActionController.close();
    await _pairHubController.close();
  }
}
