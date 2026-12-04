import 'dart:async';
import 'dart:convert';
import 'package:nsd/nsd.dart' as nsd;
import 'protocol.dart';

/// Zero-config mDNS/DNS-SD discovery client scanning `_ecosystem._tcp` on the local network.
class DiscoveryService {
  static const String serviceType = '_ecosystem._tcp';

  nsd.Discovery? _discovery;
  final Map<String, DiscoveredPeer> _peers = {};
  final StreamController<List<DiscoveredPeer>> _peersController =
      StreamController<List<DiscoveredPeer>>.broadcast();

  Stream<List<DiscoveredPeer>> get peersStream => _peersController.stream;
  List<DiscoveredPeer> get currentPeers => _peers.values.toList(growable: false);

  Future<void> start() async {
    _discovery = await nsd.startDiscovery(serviceType);
    _discovery?.addServiceListener((service, status) {
      final host = service.host;
      final port = service.port;
      final name = service.name ?? 'Ecosystem Device';

      if (status == nsd.ServiceStatus.found && host != null && port != null) {
        final txt = service.txt ?? {};
        final deviceId = _decodeTxt(txt['device_id']) ?? '$host:$port';
        final deviceType = _decodeTxt(txt['device_type']) ?? 'pc';
        final fingerprint = _decodeTxt(txt['fingerprint']) ?? 'unknown';

        _peers[deviceId] = DiscoveredPeer(
          deviceId: deviceId,
          name: name,
          deviceType: deviceType,
          host: host,
          port: port,
          fingerprint: fingerprint,
        );
        _peersController.add(currentPeers);
      } else if (status == nsd.ServiceStatus.lost) {
        _peers.removeWhere((_, peer) => peer.name == name);
        _peersController.add(currentPeers);
      }
    });
  }

  String? _decodeTxt(List<int>? bytes) {
    if (bytes == null) return null;
    return utf8.decode(bytes, allowMalformed: true);
  }

  Future<void> stop() async {
    if (_discovery != null) {
      await nsd.stopDiscovery(_discovery!);
      _discovery = null;
    }
  }

  Future<void> dispose() async {
    await stop();
    await _peersController.close();
  }
}
