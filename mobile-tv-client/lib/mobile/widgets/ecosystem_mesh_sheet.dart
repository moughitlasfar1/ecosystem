import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../../core/l10n.dart';
import '../../core/protocol.dart';
import '../../core/theme_manager.dart';
import '../../core/ui_tokens.dart';

/// Material 3 Expressive collapsible Ecosystem Mesh bottom sheet.
/// Organizes Devices & Network, Appearance & Theme, Continuity & Tools,
/// and Scenes & System into calm, borderless tonal category cards.
class EcosystemMeshSheet extends StatefulWidget {
  final EcosystemL10n l10n;
  final String publicKey;
  final ThemeManager? themeManager;

  final DiscoveredPeer? pcPeer;
  final DiscoveredPeer? tvPeer;
  final List<DiscoveredPeer> discoveredPeers;
  final Set<String> trustedIds;
  final Set<String> trustedFingerprints;
  final bool pcConnected;
  final bool tvConnected;
  final bool pcAuthenticated;
  final bool tvAuthenticated;

  final bool trustedWifiOnly;
  final List<String> trustedSsids;
  final String currentSsid;
  final bool networkAllowed;

  final bool universalControlOptIn;
  final bool accessibilityEnabled;
  final bool notifAccessEnabled;
  final bool cameraStreaming;
  final String cameraFacing;
  final String cameraResolution;
  final ValueChanged<String>? onChangeCameraResolution;
  final bool micStreaming;
  final bool audioReceiving;
  final bool phoneStateGranted;
  final bool phoneFileSharing;
  final int phoneFileSharePort;
  final bool allFilesAccessGranted;

  final VoidCallback onPairManual;
  final Future<void> Function() onRescanMdns;
  final Future<void> Function(DiscoveredPeer peer) onConnectAndPairPeer;
  final Future<Map<String, dynamic>?> Function(bool enabled)
      onSetTrustedWifiOnly;
  final Future<Map<String, dynamic>?> Function(String ssid)
      onAddTrustedWifiSsid;
  final Future<Map<String, dynamic>?> Function(String ssid)
      onRemoveTrustedWifiSsid;
  final ValueChanged<AppLocale>? onChangeLocale;
  final Future<({bool optIn, bool accEnabled})> Function(bool enabled)
      onToggleUniversalControl;
  final Future<void> Function() onToggleCamera;
  final VoidCallback? onOpenWebcamScreen;
  final VoidCallback onFlipCameraLens;
  final Future<void> Function() onToggleMic;
  final Future<void> Function() onToggleAudioReceive;
  final Future<void> Function()? onTogglePhoneFileShare;
  final VoidCallback? onRequestAllFilesAccess;
  final VoidCallback onOpenSidecar;
  final Future<void> Function() onSnapPhotoToPc;
  final Future<void> Function() onScanDocToPc;
  final Future<bool> Function() onRequestCallAutoPause;
  final VoidCallback onSwitchToTv;
  final Future<void> Function(String scene) onActivateScene;
  final VoidCallback onOpenNotificationSettings;
  final VoidCallback onRequestKeepAlive;
  final VoidCallback? onOpenSetupChecklist;

  const EcosystemMeshSheet({
    super.key,
    required this.l10n,
    required this.publicKey,
    this.themeManager,
    this.pcPeer,
    this.tvPeer,
    this.discoveredPeers = const [],
    this.trustedIds = const {},
    this.trustedFingerprints = const {},
    this.pcConnected = false,
    this.tvConnected = false,
    this.pcAuthenticated = false,
    this.tvAuthenticated = false,
    this.trustedWifiOnly = false,
    this.trustedSsids = const [],
    this.currentSsid = '',
    this.networkAllowed = true,
    this.universalControlOptIn = false,
    this.accessibilityEnabled = false,
    this.notifAccessEnabled = false,
    this.cameraStreaming = false,
    this.cameraFacing = 'back',
    this.cameraResolution = '720p',
    this.onChangeCameraResolution,
    this.micStreaming = false,
    this.audioReceiving = false,
    this.phoneStateGranted = false,
    this.phoneFileSharing = false,
    this.phoneFileSharePort = 0,
    this.allFilesAccessGranted = true,
    required this.onPairManual,
    required this.onRescanMdns,
    required this.onConnectAndPairPeer,
    required this.onSetTrustedWifiOnly,
    required this.onAddTrustedWifiSsid,
    required this.onRemoveTrustedWifiSsid,
    this.onChangeLocale,
    required this.onToggleUniversalControl,
    required this.onToggleCamera,
    this.onOpenWebcamScreen,
    required this.onFlipCameraLens,
    required this.onToggleMic,
    required this.onToggleAudioReceive,
    this.onTogglePhoneFileShare,
    this.onRequestAllFilesAccess,
    required this.onOpenSidecar,
    required this.onSnapPhotoToPc,
    required this.onScanDocToPc,
    required this.onRequestCallAutoPause,
    required this.onSwitchToTv,
    required this.onActivateScene,
    required this.onOpenNotificationSettings,
    required this.onRequestKeepAlive,
    this.onOpenSetupChecklist,
  });

  static bool _isPlaceholderFingerprint(String fp) =>
      fp.isEmpty || fp == 'manual' || fp == 'saved';

  static bool _matchesKnownPeer(DiscoveredPeer candidate, DiscoveredPeer known) {
    if (candidate.deviceId.isNotEmpty && candidate.deviceId == known.deviceId) {
      return true;
    }
    if (candidate.host == known.host && candidate.port == known.port) {
      return true;
    }
    if (!_isPlaceholderFingerprint(candidate.fingerprint) &&
        !_isPlaceholderFingerprint(known.fingerprint) &&
        candidate.fingerprint == known.fingerprint) {
      return true;
    }
    return false;
  }

  /// Returns only genuinely unpaired/new peers not already shown in the paired list.
  static List<DiscoveredPeer> filterUnpairedDiscoveredPeers({
    required List<DiscoveredPeer> discoveredPeers,
    DiscoveredPeer? pcPeer,
    DiscoveredPeer? tvPeer,
    Set<String> trustedIds = const {},
    Set<String> trustedFingerprints = const {},
  }) {
    final knownPeers = <DiscoveredPeer>[
      if (pcPeer != null) pcPeer,
      if (tvPeer != null) tvPeer,
    ];
    final seenKeys = <String>{};
    final result = <DiscoveredPeer>[];

    for (final peer in discoveredPeers) {
      final matchesKnown = knownPeers.any((k) => _matchesKnownPeer(peer, k));
      if (matchesKnown) continue;

      final dedupKey = peer.deviceId.isNotEmpty
          ? 'id:${peer.deviceId}'
          : 'addr:${peer.host}:${peer.port}';
      if (!seenKeys.add(dedupKey)) continue;

      // Also skip duplicates with same host:port
      final addrKey = 'addr:${peer.host}:${peer.port}';
      if (peer.deviceId.isNotEmpty && !seenKeys.add(addrKey)) continue;

      result.add(peer);
    }
    return result;
  }

  @override
  State<EcosystemMeshSheet> createState() => _EcosystemMeshSheetState();
}

class _EcosystemMeshSheetState extends State<EcosystemMeshSheet> {
  final Set<String> _expanded = {'devices'};

  late bool _trustedWifiOnly;
  late List<String> _trustedSsids;
  late String _currentSsid;
  late bool _networkAllowed;
  late bool _universalControlOptIn;
  late bool _accessibilityEnabled;
  late bool _phoneStateGranted;

  @override
  void initState() {
    super.initState();
    _trustedWifiOnly = widget.trustedWifiOnly;
    _trustedSsids = List.of(widget.trustedSsids);
    _currentSsid = widget.currentSsid;
    _networkAllowed = widget.networkAllowed;
    _universalControlOptIn = widget.universalControlOptIn;
    _accessibilityEnabled = widget.accessibilityEnabled;
    _phoneStateGranted = widget.phoneStateGranted;
  }

  void _toggleCategory(String id) {
    HapticFeedback.selectionClick();
    setState(() {
      if (!_expanded.add(id)) {
        _expanded.remove(id);
      }
    });
  }

  Color _cardSurface(ColorScheme cs) => cs.brightness == Brightness.dark
      ? cs.surfaceContainerHigh
      : cs.surfaceContainerLow;

  Color _innerSurface(ColorScheme cs) => cs.brightness == Brightness.dark
      ? cs.surfaceContainerHighest
      : cs.surfaceContainerLowest;

  String _devicesSummary() {
    var connected = 0;
    if (widget.pcAuthenticated) connected++;
    if (widget.tvAuthenticated) connected++;
    final countLabel =
        connected > 0 ? '$connected connected' : 'Discovering';
    final lanLabel = !_networkAllowed
        ? 'Paused'
        : (_trustedWifiOnly ? 'Trusted LAN' : 'Any Wi-Fi');
    return '$countLabel · $lanLabel';
  }

  String _appearanceSummary(ThemeManager? tm) {
    if (tm == null) {
      return 'Language · ${widget.l10n.code.toUpperCase()}';
    }
    final syncLabel = tm.themeSyncEnabled ? 'Sync On' : 'Local';
    final modeLabel = switch (tm.themeMode) {
      ThemeMode.light => 'Light',
      ThemeMode.dark => 'Dark',
      ThemeMode.system => 'System',
    };
    final paletteLabel = tm.useDynamicColor
        ? 'Dynamic'
        : (tm.activePreset?.name ?? 'Custom');
    return '$syncLabel · $modeLabel · $paletteLabel';
  }

  String _continuitySummary() {
    final active = <String>[
      if (widget.cameraStreaming) 'Camera live',
      if (widget.micStreaming) 'Mic live',
      if (widget.audioReceiving) 'Audio live',
      if (widget.phoneFileSharing) 'Files shared',
    ];
    if (active.isNotEmpty) return active.join(' · ');
    return 'Camera, Mic, Audio, Display';
  }

  String _scenesSummary() {
    return widget.notifAccessEnabled
        ? 'Home / Movie · Notifications On'
        : 'Home / Movie · Keep Alive';
  }

  void _applyWifiResult(Map<String, dynamic>? next) {
    if (next == null || !mounted) return;
    setState(() {
      if (next.containsKey('trustedWifiOnly')) {
        _trustedWifiOnly = next['trustedWifiOnly'] == true;
      }
      if (next.containsKey('trustedSsids')) {
        _trustedSsids =
            (next['trustedSsids'] as List?)?.cast<String>() ?? const [];
      }
      if (next.containsKey('currentSsid')) {
        _currentSsid = (next['currentSsid'] as String?) ?? '';
      }
      if (next.containsKey('networkAllowed')) {
        _networkAllowed = next['networkAllowed'] != false;
      }
    });
  }

  Widget _buildContent(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final tm = widget.themeManager;
    final unpairedPeers = EcosystemMeshSheet.filterUnpairedDiscoveredPeers(
      discoveredPeers: widget.discoveredPeers,
      pcPeer: widget.pcPeer,
      tvPeer: widget.tvPeer,
      trustedIds: widget.trustedIds,
      trustedFingerprints: widget.trustedFingerprints,
    );

    return SafeArea(
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(20, 4, 20, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            // Sheet Header
            Row(
              crossAxisAlignment: CrossAxisAlignment.center,
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        widget.l10n.t('mesh.title'),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 22,
                          fontWeight: FontWeight.w900,
                          letterSpacing: -0.5,
                          color: cs.onSurface,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        widget.l10n.t('mesh.subtitle'),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w600,
                          color: cs.onSurfaceVariant,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 12),
                FilledButton.icon(
                  key: const Key('mesh_pair_ip_btn'),
                  style: FilledButton.styleFrom(
                    backgroundColor: cs.primary,
                    foregroundColor: cs.onPrimary,
                    elevation: 0,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 10,
                    ),
                    shape: const StadiumBorder(),
                  ),
                  onPressed: () {
                    Navigator.pop(context);
                    widget.onPairManual();
                  },
                  icon: const Icon(Icons.add_link_rounded, size: 18),
                  label: const Text('Pair / IP'),
                ),
              ],
            ),

            const SizedBox(height: 16),

            // 1. Devices & Network
            _MeshCategoryCard(
              id: 'devices',
              icon: Icons.hub_rounded,
              title: 'Devices & Network',
              summary: _devicesSummary(),
              expanded: _expanded.contains('devices'),
              surfaceColor: _cardSurface(cs),
              onToggle: () => _toggleCategory('devices'),
              child: _buildDevicesSection(cs, unpairedPeers),
            ),

            const SizedBox(height: 12),

            // 2. Appearance & Theme
            _MeshCategoryCard(
              id: 'appearance',
              icon: Icons.palette_rounded,
              title: 'Appearance & Theme',
              summary: _appearanceSummary(tm),
              expanded: _expanded.contains('appearance'),
              surfaceColor: _cardSurface(cs),
              onToggle: () => _toggleCategory('appearance'),
              child: _buildAppearanceSection(cs, tm),
            ),

            const SizedBox(height: 12),

            // 3. Continuity & Tools
            _MeshCategoryCard(
              id: 'continuity',
              icon: Icons.devices_other_rounded,
              title: 'Continuity & Tools',
              summary: _continuitySummary(),
              expanded: _expanded.contains('continuity'),
              surfaceColor: _cardSurface(cs),
              onToggle: () => _toggleCategory('continuity'),
              child: _buildContinuitySection(cs),
            ),

            const SizedBox(height: 12),

            // 4. Scenes & System
            _MeshCategoryCard(
              id: 'scenes',
              icon: Icons.auto_awesome_rounded,
              title: 'Scenes & System',
              summary: _scenesSummary(),
              expanded: _expanded.contains('scenes'),
              surfaceColor: _cardSurface(cs),
              onToggle: () => _toggleCategory('scenes'),
              child: _buildScenesSection(cs),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildDevicesSection(
    ColorScheme cs,
    List<DiscoveredPeer> unpairedPeers,
  ) {
    final inner = _innerSurface(cs);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _buildPairedPeerRow(
          cs: cs,
          bg: inner,
          icon: Icons.computer_rounded,
          title: widget.pcPeer?.name ?? 'Linux PC',
          subtitle: widget.pcPeer != null
              ? '${widget.pcPeer!.host}:${widget.pcPeer!.port} · '
                  '${widget.pcAuthenticated ? 'Encrypted link' : (widget.pcConnected ? 'Pairing needed' : 'Standby')}'
              : 'Not linked yet',
          connected: widget.pcAuthenticated,
          accentBg: cs.primaryContainer,
          accentFg: cs.onPrimaryContainer,
          onTap: widget.pcPeer != null
              ? () {
                  Navigator.pop(context);
                  unawaited(widget.onConnectAndPairPeer(widget.pcPeer!));
                }
              : null,
        ),
        const SizedBox(height: 8),
        _buildPairedPeerRow(
          cs: cs,
          bg: inner,
          icon: Icons.tv_rounded,
          title: widget.tvPeer?.name ?? 'Android TV',
          subtitle: widget.tvPeer != null
              ? '${widget.tvPeer!.host}:${widget.tvPeer!.port} · '
                  '${widget.tvAuthenticated ? 'Direct encrypted P2P' : (widget.tvConnected ? 'Pairing needed' : 'Standby')}'
              : 'Waiting for TV on Wi-Fi',
          connected: widget.tvAuthenticated,
          accentBg: cs.secondaryContainer,
          accentFg: cs.onSecondaryContainer,
          onTap: widget.tvPeer != null
              ? () {
                  Navigator.pop(context);
                  unawaited(widget.onConnectAndPairPeer(widget.tvPeer!));
                }
              : null,
        ),
        if (unpairedPeers.isNotEmpty) ...[
          const SizedBox(height: 14),
          Text(
            'DISCOVERED ON WI-FI',
            key: const Key('mesh_discovered_section'),
            style: TextStyle(
              fontSize: 11,
              fontWeight: FontWeight.w800,
              letterSpacing: 0.9,
              color: cs.primary,
            ),
          ),
          const SizedBox(height: 8),
          for (final peer in unpairedPeers)
            Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: Material(
                color: inner,
                borderRadius: BorderRadius.circular(18),
                child: ListTile(
                  dense: true,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(18),
                  ),
                  leading: Icon(
                    peer.deviceType == 'tv'
                        ? Icons.tv_rounded
                        : Icons.computer_rounded,
                    color: cs.primary,
                  ),
                  title: Text(
                    peer.name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontWeight: FontWeight.w800,
                      color: cs.onSurface,
                    ),
                  ),
                  subtitle: Text(
                    '${peer.host}:${peer.port}',
                    style: TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 11,
                      color: cs.onSurfaceVariant,
                    ),
                  ),
                  trailing: Icon(
                    Icons.add_circle_outline_rounded,
                    color: cs.primary,
                    size: 20,
                  ),
                  onTap: () {
                    Navigator.pop(context);
                    unawaited(widget.onConnectAndPairPeer(peer));
                  },
                ),
              ),
            ),
        ],
        const SizedBox(height: 12),
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
          decoration: BoxDecoration(
            color: inner,
            borderRadius: BorderRadius.circular(18),
          ),
          child: Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      'Ed25519 Identity',
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w700,
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      middleTruncate(widget.publicKey, maxChars: 18),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: 'monospace',
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                        color: cs.onSurface,
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              FilledButton.tonalIcon(
                key: const Key('mesh_rescan_mdns_btn'),
                style: FilledButton.styleFrom(
                  elevation: 0,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 8,
                  ),
                  shape: const StadiumBorder(),
                ),
                onPressed: () => unawaited(widget.onRescanMdns()),
                icon: const Icon(Icons.radar_rounded, size: 16),
                label: const Text('Rescan'),
              ),
            ],
          ),
        ),
        const SizedBox(height: 6),
        SwitchListTile.adaptive(
          contentPadding: const EdgeInsets.symmetric(horizontal: 4),
          title: Text(
            widget.l10n.t('wifi.trusted_only'),
            style: TextStyle(
              fontWeight: FontWeight.w800,
              fontSize: 14,
              color: cs.onSurface,
            ),
          ),
          subtitle: Text(
            _currentSsid.isEmpty
                ? (_networkAllowed
                    ? 'Any Wi-Fi active'
                    : 'Paused — grant location/SSID or disable filter')
                : 'Current Wi-Fi: $_currentSsid (${_networkAllowed ? "Trusted" : "Paused"})',
            style: TextStyle(fontSize: 12, color: cs.onSurfaceVariant),
          ),
          value: _trustedWifiOnly,
          onChanged: (val) async {
            final next = await widget.onSetTrustedWifiOnly(val);
            _applyWifiResult(next);
          },
        ),
        if ((_currentSsid.isNotEmpty && !_trustedSsids.contains(_currentSsid)) ||
            _trustedSsids.isNotEmpty) ...[
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              if (_currentSsid.isNotEmpty &&
                  !_trustedSsids.contains(_currentSsid))
                ActionChip(
                  backgroundColor: cs.tertiaryContainer,
                  side: BorderSide.none,
                  label: Text(
                    '${widget.l10n.t('wifi.trust_current')} ($_currentSsid)',
                    style: TextStyle(
                      color: cs.onTertiaryContainer,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  onPressed: () async {
                    final next =
                        await widget.onAddTrustedWifiSsid(_currentSsid);
                    _applyWifiResult(next);
                  },
                ),
              for (final ssid in _trustedSsids)
                InputChip(
                  label: Text(ssid),
                  side: BorderSide.none,
                  onDeleted: () async {
                    final next = await widget.onRemoveTrustedWifiSsid(ssid);
                    _applyWifiResult(next);
                  },
                ),
            ],
          ),
        ],
        if (widget.onOpenSetupChecklist != null) ...[
          const SizedBox(height: 10),
          Material(
            color: inner,
            borderRadius: BorderRadius.circular(18),
            child: ListTile(
              key: const Key('mesh_setup_checklist_btn'),
              dense: true,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(18),
              ),
              leading: Icon(Icons.checklist_rounded, color: cs.primary),
              title: Text(
                'Setup Checklist',
                style: TextStyle(
                  fontWeight: FontWeight.w800,
                  fontSize: 14,
                  color: cs.onSurface,
                ),
              ),
              subtitle: Text(
                'Review pairing & background permissions',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(fontSize: 11, color: cs.onSurfaceVariant),
              ),
              trailing: Icon(
                Icons.chevron_right_rounded,
                color: cs.onSurfaceVariant,
              ),
              onTap: () {
                Navigator.pop(context);
                widget.onOpenSetupChecklist?.call();
              },
            ),
          ),
        ],
      ],
    );
  }

  Widget _buildPairedPeerRow({
    required ColorScheme cs,
    required Color bg,
    required IconData icon,
    required String title,
    required String subtitle,
    required bool connected,
    required Color accentBg,
    required Color accentFg,
    VoidCallback? onTap,
  }) {
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(18),
      child: InkWell(
        borderRadius: BorderRadius.circular(18),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
          child: Row(
            children: [
              Container(
                width: 40,
                height: 40,
                decoration: BoxDecoration(
                  color: connected ? accentBg : cs.surfaceContainerHighest,
                  borderRadius: BorderRadius.circular(14),
                ),
                child: Icon(
                  icon,
                  size: 20,
                  color: connected ? accentFg : cs.onSurfaceVariant,
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        EcosystemStatusDot(connected: connected, size: 7),
                        const SizedBox(width: 6),
                        Expanded(
                          child: Text(
                            title,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 14,
                              fontWeight: FontWeight.w800,
                              color: cs.onSurface,
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 2),
                    Text(
                      subtitle,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w600,
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              Icon(
                connected
                    ? Icons.verified_user_rounded
                    : Icons.radio_button_unchecked_rounded,
                size: 20,
                color: connected ? accentFg : cs.outline,
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildAppearanceSection(ColorScheme cs, ThemeManager? tm) {
    final activePresetName = tm == null
        ? ''
        : (tm.useDynamicColor
            ? 'Material You'
            : (tm.activePreset?.name ?? 'Custom'));

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (tm != null) ...[
          SwitchListTile.adaptive(
            contentPadding: const EdgeInsets.symmetric(horizontal: 4),
            title: Text(
              'Material 3 Expressive Theme Sync',
              style: TextStyle(
                fontWeight: FontWeight.w800,
                fontSize: 14,
                color: cs.onSurface,
              ),
            ),
            subtitle: Text(
              tm.themeSyncEnabled
                  ? 'Synced automatically across devices'
                  : 'Local theme only',
              style: TextStyle(fontSize: 12, color: cs.onSurfaceVariant),
            ),
            value: tm.themeSyncEnabled,
            onChanged: (v) async {
              await tm.setThemeSyncEnabled(v);
              if (mounted) setState(() {});
            },
          ),
          const SizedBox(height: 6),
          SegmentedButton<ThemeMode>(
            segments: const [
              ButtonSegment(
                value: ThemeMode.system,
                label: Text('System'),
                icon: Icon(Icons.brightness_auto_rounded, size: 16),
              ),
              ButtonSegment(
                value: ThemeMode.light,
                label: Text('Light'),
                icon: Icon(Icons.light_mode_rounded, size: 16),
              ),
              ButtonSegment(
                value: ThemeMode.dark,
                label: Text('Dark'),
                icon: Icon(Icons.dark_mode_rounded, size: 16),
              ),
            ],
            selected: {tm.themeMode},
            onSelectionChanged: (sel) async {
              await tm.setThemeMode(sel.first);
              if (mounted) setState(() {});
            },
          ),
          const SizedBox(height: 8),
          SwitchListTile.adaptive(
            contentPadding: const EdgeInsets.symmetric(horizontal: 4),
            secondary: tm.capturedDynamicSeed != null
                ? CircleAvatar(
                    backgroundColor: Color(tm.capturedDynamicSeed!),
                    radius: 12,
                  )
                : null,
            title: Text(
              'Dynamic Wallpaper Color (Material You)',
              style: TextStyle(
                fontWeight: FontWeight.w800,
                fontSize: 14,
                color: cs.onSurface,
              ),
            ),
            subtitle: Text(
              tm.useDynamicColor
                  ? (tm.capturedDynamicSeed != null
                      ? 'Captured system wallpaper seed active'
                      : 'Android 12+ wallpaper seed active')
                  : 'Using selected seed palette below',
              style: TextStyle(fontSize: 12, color: cs.onSurfaceVariant),
            ),
            value: tm.useDynamicColor,
            onChanged: (v) async {
              await tm.setUseDynamicColor(v);
              if (mounted) setState(() {});
            },
          ),
          const SizedBox(height: 6),
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              Text(
                'Palette',
                style: TextStyle(
                  fontSize: 12,
                  fontWeight: FontWeight.w700,
                  color: cs.onSurfaceVariant,
                ),
              ),
              Text(
                activePresetName,
                style: TextStyle(
                  fontSize: 12,
                  fontWeight: FontWeight.w800,
                  color: cs.primary,
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          SizedBox(
            key: const Key('mesh_color_swatches'),
            height: 46,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: kEcosystemColorPresets.length,
              separatorBuilder: (_, __) => const SizedBox(width: 10),
              itemBuilder: (_, i) {
                final preset = kEcosystemColorPresets[i];
                final selected = !tm.useDynamicColor &&
                    (tm.presetId == preset.id ||
                        tm.seedValue == preset.seedArgb);
                final checkColor =
                    preset.seedColor.computeLuminance() > 0.5
                        ? Colors.black87
                        : Colors.white;
                return Tooltip(
                  message: preset.name,
                  child: Semantics(
                    button: true,
                    selected: selected,
                    label: preset.name,
                    child: GestureDetector(
                      key: Key('mesh_swatch_${preset.id}'),
                      onTap: () async {
                        HapticFeedback.selectionClick();
                        await tm.selectPreset(preset);
                        if (mounted) setState(() {});
                      },
                      child: AnimatedContainer(
                        duration: const Duration(milliseconds: 160),
                        curve: kEaseOut,
                        width: 38,
                        height: 38,
                        padding: const EdgeInsets.all(2.5),
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          border: Border.all(
                            color: selected ? cs.primary : Colors.transparent,
                            width: 2.5,
                          ),
                        ),
                        child: Container(
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            color: preset.seedColor,
                          ),
                          child: selected
                              ? Icon(Icons.check_rounded,
                                  size: 16, color: checkColor)
                              : null,
                        ),
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
          const SizedBox(height: 12),
        ],
        Row(
          children: [
            Text(
              widget.l10n.t('lang.title'),
              style: TextStyle(
                fontSize: 13,
                fontWeight: FontWeight.w800,
                color: cs.onSurface,
              ),
            ),
            const Spacer(),
            for (final loc in AppLocale.values) ...[
              Padding(
                padding: const EdgeInsets.only(left: 6),
                child: ChoiceChip(
                  label: Text(EcosystemL10n(loc).code.toUpperCase()),
                  side: BorderSide.none,
                  selected: widget.l10n.locale == loc,
                  onSelected: (_) {
                    widget.onChangeLocale?.call(loc);
                    Navigator.pop(context);
                  },
                ),
              ),
            ],
          ],
        ),
      ],
    );
  }

  Widget _buildContinuitySection(ColorScheme cs) {
    final inner = _innerSurface(cs);
    final tiles = <Widget>[
      _ContinuityToolTile(
        icon: widget.cameraStreaming
            ? Icons.videocam_rounded
            : Icons.videocam_outlined,
        label: widget.cameraStreaming ? 'Webcam Live' : 'PC Webcam',
        active: widget.cameraStreaming,
        bg: widget.cameraStreaming ? cs.secondaryContainer : inner,
        fg: widget.cameraStreaming ? cs.onSecondaryContainer : cs.onSurface,
        onTap: () {
          Navigator.pop(context);
          if (widget.onOpenWebcamScreen != null) {
            widget.onOpenWebcamScreen!();
          } else {
            unawaited(widget.onToggleCamera());
          }
        },
      ),
      if (widget.cameraStreaming)
        _ContinuityToolTile(
          icon: Icons.cameraswitch_rounded,
          label: 'Flip Lens',
          active: false,
          bg: inner,
          fg: cs.onSurface,
          onTap: () {
            Navigator.pop(context);
            widget.onFlipCameraLens();
          },
        ),
      _ContinuityToolTile(
        icon: widget.micStreaming ? Icons.mic_rounded : Icons.mic_none_rounded,
        label: widget.micStreaming ? 'Stop Mic' : 'Continuity Mic',
        active: widget.micStreaming,
        bg: widget.micStreaming ? cs.tertiaryContainer : inner,
        fg: widget.micStreaming ? cs.onTertiaryContainer : cs.onSurface,
        onTap: () {
          Navigator.pop(context);
          unawaited(widget.onToggleMic());
        },
      ),
      _ContinuityToolTile(
        icon: widget.audioReceiving
            ? Icons.headphones_rounded
            : Icons.headphones_outlined,
        label: widget.audioReceiving ? 'Stop PC Audio' : 'PC Audio Sink',
        active: widget.audioReceiving,
        bg: widget.audioReceiving ? cs.primaryContainer : inner,
        fg: widget.audioReceiving ? cs.onPrimaryContainer : cs.onSurface,
        onTap: () {
          Navigator.pop(context);
          unawaited(widget.onToggleAudioReceive());
        },
      ),
      if (widget.pcAuthenticated && widget.pcPeer != null)
        _ContinuityToolTile(
          icon: Icons.desktop_windows_rounded,
          label: 'Sidecar Display',
          active: false,
          bg: inner,
          fg: cs.onSurface,
          onTap: () {
            Navigator.pop(context);
            widget.onOpenSidecar();
          },
        ),
      if (widget.pcAuthenticated)
        _ContinuityToolTile(
          icon: Icons.photo_camera_rounded,
          label: 'Snap Photo → PC',
          active: false,
          bg: inner,
          fg: cs.onSurface,
          onTap: () {
            Navigator.pop(context);
            unawaited(widget.onSnapPhotoToPc());
          },
        ),
      if (widget.pcAuthenticated)
        _ContinuityToolTile(
          icon: Icons.document_scanner_rounded,
          label: 'Scan Doc → PC',
          active: false,
          bg: inner,
          fg: cs.onSurface,
          onTap: () {
            Navigator.pop(context);
            unawaited(widget.onScanDocToPc());
          },
        ),
      if (widget.onTogglePhoneFileShare != null)
        _ContinuityToolTile(
          icon: widget.phoneFileSharing
              ? Icons.folder_shared_rounded
              : Icons.folder_open_rounded,
          label: widget.phoneFileSharing
              ? (widget.phoneFileSharePort > 0
                  ? 'Stop Share (:${widget.phoneFileSharePort})'
                  : 'Stop File Share')
              : 'Mount in Dolphin',
          active: widget.phoneFileSharing,
          bg: widget.phoneFileSharing ? cs.primaryContainer : inner,
          fg: widget.phoneFileSharing ? cs.onPrimaryContainer : cs.onSurface,
          onTap: () {
            Navigator.pop(context);
            unawaited(widget.onTogglePhoneFileShare!());
          },
        ),
    ];

    final rows = <Widget>[];
    for (var i = 0; i < tiles.length; i += 2) {
      final hasSecond = i + 1 < tiles.length;
      rows.add(
        Padding(
          padding: EdgeInsets.only(bottom: i + 2 < tiles.length ? 10 : 0),
          child: Row(
            children: [
              Expanded(child: tiles[i]),
              const SizedBox(width: 10),
              Expanded(
                child: hasSecond ? tiles[i + 1] : const SizedBox.shrink(),
              ),
            ],
          ),
        ),
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ...rows,
        if (widget.onChangeCameraResolution != null) ...[
          const SizedBox(height: 8),
          Row(
            children: [
              Text(
                'Webcam',
                style: TextStyle(
                  fontSize: 12,
                  fontWeight: FontWeight.w700,
                  color: cs.onSurfaceVariant,
                ),
              ),
              const SizedBox(width: 8),
              ChoiceChip(
                label: const Text('720p30'),
                side: BorderSide.none,
                visualDensity: VisualDensity.compact,
                selected: widget.cameraResolution != '1080p',
                onSelected: (_) {
                  HapticFeedback.selectionClick();
                  widget.onChangeCameraResolution!('720p');
                },
              ),
              const SizedBox(width: 6),
              ChoiceChip(
                label: const Text('1080p30'),
                side: BorderSide.none,
                visualDensity: VisualDensity.compact,
                selected: widget.cameraResolution == '1080p',
                onSelected: (_) {
                  HapticFeedback.selectionClick();
                  widget.onChangeCameraResolution!('1080p');
                },
              ),
              const Spacer(),
              Text(
                widget.cameraFacing == 'front' ? 'Front' : 'Back',
                style: TextStyle(
                  fontSize: 11,
                  fontWeight: FontWeight.w700,
                  color: cs.onSurfaceVariant,
                ),
              ),
            ],
          ),
        ],
        if (!widget.allFilesAccessGranted &&
            widget.onRequestAllFilesAccess != null) ...[
          const SizedBox(height: 10),
          Material(
            color: cs.secondaryContainer,
            borderRadius: BorderRadius.circular(16),
            child: ListTile(
              dense: true,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(16),
              ),
              leading: Icon(Icons.folder_off_outlined,
                  color: cs.onSecondaryContainer),
              title: Text(
                'Grant All Files Access',
                style: TextStyle(
                  fontWeight: FontWeight.w800,
                  fontSize: 13,
                  color: cs.onSecondaryContainer,
                ),
              ),
              subtitle: Text(
                'Needed to browse every folder in KDE Dolphin wirelessly.',
                style: TextStyle(
                  fontSize: 11,
                  color: cs.onSecondaryContainer.withValues(alpha: 0.85),
                ),
              ),
              trailing: Icon(Icons.open_in_new_rounded,
                  size: 18, color: cs.onSecondaryContainer),
              onTap: () {
                Navigator.pop(context);
                widget.onRequestAllFilesAccess!();
              },
            ),
          ),
        ],
        const SizedBox(height: 10),
        SwitchListTile.adaptive(
          contentPadding: const EdgeInsets.symmetric(horizontal: 4),
          title: Text(
            'Universal Control (Wi-Fi Cursor)',
            style: TextStyle(
              fontWeight: FontWeight.w800,
              fontSize: 14,
              color: cs.onSurface,
            ),
          ),
          subtitle: Text(
            _universalControlOptIn
                ? (_accessibilityEnabled
                    ? 'Active — turn off to invoke disableSelf() for banking app RASP safety.'
                    : 'Opt-in enabled — enable in Android Accessibility settings when needed.')
                : 'Opt-in cursor injection. Turning off calls disableSelf() for banking app (RASP) safety.',
            style: TextStyle(fontSize: 12, color: cs.onSurfaceVariant),
          ),
          value: _universalControlOptIn,
          onChanged: (val) async {
            final res = await widget.onToggleUniversalControl(val);
            if (!mounted) return;
            setState(() {
              _universalControlOptIn = res.optIn;
              _accessibilityEnabled = res.accEnabled;
            });
          },
        ),
        SwitchListTile.adaptive(
          contentPadding: const EdgeInsets.symmetric(horizontal: 4),
          title: Text(
            _phoneStateGranted ? 'Call Auto-Pause On' : 'Call Auto-Pause',
            style: TextStyle(
              fontWeight: FontWeight.w800,
              fontSize: 14,
              color: cs.onSurface,
            ),
          ),
          subtitle: Text(
            'Auto-pause active PC/TV media on incoming calls',
            style: TextStyle(fontSize: 12, color: cs.onSurfaceVariant),
          ),
          value: _phoneStateGranted,
          onChanged: (_) async {
            final ok = await widget.onRequestCallAutoPause();
            if (!mounted) return;
            setState(() => _phoneStateGranted = ok);
          },
        ),
        const SizedBox(height: 6),
        Material(
          color: inner,
          borderRadius: BorderRadius.circular(18),
          child: ListTile(
            dense: true,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(18),
            ),
            leading: Icon(Icons.tv_rounded, color: cs.primary),
            title: Text(
              'TV Receiver Mode',
              style: TextStyle(
                fontWeight: FontWeight.w800,
                fontSize: 14,
                color: cs.onSurface,
              ),
            ),
            trailing: Icon(
              Icons.chevron_right_rounded,
              color: cs.onSurfaceVariant,
            ),
            onTap: () {
              Navigator.pop(context);
              widget.onSwitchToTv();
            },
          ),
        ),
      ],
    );
  }

  Widget _buildScenesSection(ColorScheme cs) {
    final inner = _innerSurface(cs);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(
              child: FilledButton.icon(
                style: FilledButton.styleFrom(
                  backgroundColor: cs.primaryContainer,
                  foregroundColor: cs.onPrimaryContainer,
                  elevation: 0,
                  padding: const EdgeInsets.symmetric(vertical: 12),
                  shape: const StadiumBorder(),
                ),
                onPressed: () {
                  Navigator.pop(context);
                  unawaited(widget.onActivateScene('home'));
                },
                icon: const Icon(Icons.home_rounded, size: 18),
                label: Text(
                  widget.l10n.t('scene.home'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontWeight: FontWeight.w800),
                ),
              ),
            ),
            const SizedBox(width: 10),
            Expanded(
              child: FilledButton.icon(
                style: FilledButton.styleFrom(
                  backgroundColor: cs.secondaryContainer,
                  foregroundColor: cs.onSecondaryContainer,
                  elevation: 0,
                  padding: const EdgeInsets.symmetric(vertical: 12),
                  shape: const StadiumBorder(),
                ),
                onPressed: () {
                  Navigator.pop(context);
                  unawaited(widget.onActivateScene('movie'));
                },
                icon: const Icon(Icons.movie_rounded, size: 18),
                label: Text(
                  widget.l10n.t('scene.movie'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontWeight: FontWeight.w800),
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 10),
        Material(
          color: inner,
          borderRadius: BorderRadius.circular(18),
          child: ListTile(
            dense: true,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(18),
            ),
            leading: Icon(
              widget.notifAccessEnabled
                  ? Icons.notifications_active_rounded
                  : Icons.notifications_none_rounded,
              color: cs.primary,
            ),
            title: Text(
              widget.notifAccessEnabled
                  ? 'Notifications On'
                  : 'Enable Notifications',
              style: TextStyle(
                fontWeight: FontWeight.w800,
                fontSize: 14,
                color: cs.onSurface,
              ),
            ),
            trailing: Icon(
              Icons.chevron_right_rounded,
              color: cs.onSurfaceVariant,
            ),
            onTap: () {
              Navigator.pop(context);
              widget.onOpenNotificationSettings();
            },
          ),
        ),
        const SizedBox(height: 8),
        Material(
          color: inner,
          borderRadius: BorderRadius.circular(18),
          child: ListTile(
            dense: true,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(18),
            ),
            leading: Icon(Icons.bolt_rounded, color: cs.primary),
            title: Text(
              'Keep Alive',
              style: TextStyle(
                fontWeight: FontWeight.w800,
                fontSize: 14,
                color: cs.onSurface,
              ),
            ),
            subtitle: Text(
              'Disable battery optimizations for reliable background sync',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(fontSize: 11, color: cs.onSurfaceVariant),
            ),
            trailing: Icon(
              Icons.chevron_right_rounded,
              color: cs.onSurfaceVariant,
            ),
            onTap: () {
              Navigator.pop(context);
              widget.onRequestKeepAlive();
            },
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final tm = widget.themeManager;
    if (tm == null) return _buildContent(context);
    return ListenableBuilder(
      listenable: tm,
      builder: (context, _) => _buildContent(context),
    );
  }
}

class _MeshCategoryCard extends StatelessWidget {
  final String id;
  final IconData icon;
  final String title;
  final String summary;
  final bool expanded;
  final Color surfaceColor;
  final VoidCallback onToggle;
  final Widget child;

  const _MeshCategoryCard({
    required this.id,
    required this.icon,
    required this.title,
    required this.summary,
    required this.expanded,
    required this.surfaceColor,
    required this.onToggle,
    required this.child,
  });

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return DecoratedBox(
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(24),
        boxShadow: [
          BoxShadow(
            color: cs.shadow.withValues(alpha: 0.05),
            blurRadius: 10,
            offset: const Offset(0, 3),
          ),
        ],
      ),
      child: Material(
        color: surfaceColor,
        borderRadius: BorderRadius.circular(24),
        clipBehavior: Clip.antiAlias,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            InkWell(
              key: Key('mesh_cat_$id'),
              borderRadius: BorderRadius.circular(24),
              onTap: onToggle,
              child: Padding(
                padding: const EdgeInsets.fromLTRB(14, 12, 12, 12),
                child: Row(
                  children: [
                    Container(
                      width: 38,
                      height: 38,
                      decoration: BoxDecoration(
                        color: expanded
                            ? cs.primaryContainer
                            : cs.surfaceContainerHighest,
                        borderRadius: BorderRadius.circular(14),
                      ),
                      child: Icon(
                        icon,
                        size: 20,
                        color: expanded
                            ? cs.onPrimaryContainer
                            : cs.onSurfaceVariant,
                      ),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            title,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 15,
                              fontWeight: FontWeight.w800,
                              color: cs.onSurface,
                            ),
                          ),
                          const SizedBox(height: 1),
                          Text(
                            summary,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 12,
                              fontWeight: FontWeight.w600,
                              color: cs.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(width: 8),
                    AnimatedRotation(
                      turns: expanded ? 0.5 : 0.0,
                      duration: const Duration(milliseconds: 180),
                      curve: kEaseOut,
                      child: Icon(
                        Icons.keyboard_arrow_down_rounded,
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
            ),
            if (expanded)
              TweenAnimationBuilder<double>(
                key: ValueKey('mesh_body_$id'),
                tween: Tween(begin: 0.0, end: 1.0),
                duration: const Duration(milliseconds: 180),
                curve: kEaseOut,
                builder: (context, t, bodyChild) => Opacity(
                  opacity: t,
                  child: Transform.translate(
                    offset: Offset(0, (1 - t) * -6),
                    child: bodyChild,
                  ),
                ),
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(14, 0, 14, 14),
                  child: child,
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _ContinuityToolTile extends StatelessWidget {
  final IconData icon;
  final String label;
  final bool active;
  final Color bg;
  final Color fg;
  final VoidCallback onTap;

  const _ContinuityToolTile({
    required this.icon,
    required this.label,
    required this.active,
    required this.bg,
    required this.fg,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(18),
      child: InkWell(
        borderRadius: BorderRadius.circular(18),
        onTap: onTap,
        child: Container(
          constraints: const BoxConstraints(minHeight: 68),
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 12),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(icon, size: 20, color: fg),
              const SizedBox(height: 6),
              Text(
                label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: 12,
                  fontWeight: active ? FontWeight.w900 : FontWeight.w800,
                  color: fg,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
