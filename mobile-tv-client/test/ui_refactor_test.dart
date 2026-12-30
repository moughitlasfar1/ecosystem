import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:ecosystem_mobile_tv_client/core/clipboard_bridge.dart';
import 'package:ecosystem_mobile_tv_client/core/l10n.dart';
import 'package:ecosystem_mobile_tv_client/core/protocol.dart';
import 'package:ecosystem_mobile_tv_client/core/theme_manager.dart';
import 'package:ecosystem_mobile_tv_client/core/ui_tokens.dart';
import 'package:ecosystem_mobile_tv_client/mobile/mobile_home.dart';
import 'package:ecosystem_mobile_tv_client/mobile/webcam_preview_screen.dart';
import 'package:ecosystem_mobile_tv_client/mobile/widgets/ecosystem_mesh_sheet.dart';
import 'package:ecosystem_mobile_tv_client/mobile/widgets/one_handed_home_sheet.dart';
import 'package:ecosystem_mobile_tv_client/tv/tv_home.dart';

class _FakeTvPlatformBridge extends PlatformBridge {
  final StreamController<EcosystemMessage> _localCtrl =
      StreamController<EcosystemMessage>.broadcast();
  bool pairingEnabledCalled = false;

  @override
  Stream<EcosystemMessage> get localPeerMessages => _localCtrl.stream;

  @override
  Future<void> startClipboardService({
    String? deviceId,
    String? privateSeedB64,
  }) async {}

  @override
  Future<Map<String, dynamic>?> getLocalServerInfo() async => {
        'pairingOpen': true,
        'pairingRemainingSecs': 120,
        'pin': '482913',
        'fingerprint': 'ed25519abcdef1234567890fedcba8f4c',
      };

  @override
  Future<DiscoveredPeer?> getSavedPeer({String role = 'pc'}) async => null;

  @override
  Future<String?> enableLocalPairing() async {
    pairingEnabledCalled = true;
    return '482913';
  }

  void disposeFake() {
    _localCtrl.close();
  }
}

void main() {
  setUp(() {
    SharedPreferences.setMockInitialValues({});
  });

  test('middleTruncate preserves extensions/hashes and never truncates numbers',
      () {
    expect(middleTruncate('ecosystem-release-build-v1.9.apk', maxChars: 20),
        contains('…'));
    expect(middleTruncate('ecosystem-release-build-v1.9.apk', maxChars: 20),
        endsWith('.apk'));
    expect(middleTruncate('ed25519_0123456789abcdef8f4c.pub', maxChars: 18),
        contains('…'));
    expect(middleTruncate('ed25519_0123456789abcdef8f4c.pub', maxChars: 18),
        endsWith('.pub'));
    expect(middleTruncate('100%', maxChars: 3), '100%');
    expect(middleTruncate('1234567890', maxChars: 5), '1234567890');
    expect(formatClipPreview('https://example.com/very/long/path/to/file.apk', maxChars: 28),
        contains('…'));
  });

  test('InMemoryClipboardRingBuffer caps at 3, deduplicates, and orders newest first',
      () {
    final ring = InMemoryClipboardRingBuffer(maxItems: 3);
    ring.push('first', source: 'CachyOS');
    ring.push('second', source: 'Pixel 9');
    ring.push('third', source: 'Smart TV');
    ring.push('fourth', source: 'CachyOS');
    expect(ring.items.length, 3);
    expect(ring.items.map((e) => e.text).toList(), ['fourth', 'third', 'second']);

    // Re-pushing existing item moves it to front without duplicating
    ring.push('second', source: 'Pixel 9');
    expect(ring.items.length, 3);
    expect(ring.items.map((e) => e.text).toList(), ['second', 'fourth', 'third']);
  });

  testWidgets('OneHandedHomeSheet renders 3 device pills, unified media card, and max 3 clip items',
      (tester) async {
    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    String selected = 'pc';
    String? copiedText;
    String? sentText;
    String? mediaAction;
    final ring = InMemoryClipboardRingBuffer(maxItems: 3)
      ..push('one', source: 'CachyOS')
      ..push('two', source: 'Pixel 9')
      ..push('https://example.com/some/very/long/url/ecosystem.apk', source: 'CachyOS');

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Align(
            alignment: Alignment.bottomCenter,
            child: OneHandedHomeSheet(
              devices: const [
                HomeDevicePill(id: 'pc', label: 'CachyOS', connected: true),
                HomeDevicePill(id: 'phone', label: 'Pixel 9', connected: true),
                HomeDevicePill(id: 'tv', label: 'Smart TV', connected: false),
              ],
              activeTarget: selected,
              onSelectTarget: (t) => selected = t,
              activeMedia: const {
                'title': 'Midnight City',
                'artist': 'M83',
                'player': 'Spotify',
                'status': 'paused',
                'volume': 0.72,
                'muted': false,
              },
              activeOnline: true,
              onMediaControl: (a, {double? volume, int? positionMs}) =>
                  mediaAction = a,
              recentClipboard: ring.items,
              onCopyClip: (item) => copiedText = item.text,
              onSendClip: (item) => sentText = item.text,
              onPushCurrentClipboard: () {},
              onOpenTouchpad: () {},
              onOpenRemote: () {},
              onOpenFiles: () {},
              onOpenDesk: () {},
            ),
          ),
        ),
      ),
    );

    expect(find.text('CachyOS'), findsAtLeastNWidgets(1));
    expect(find.text('Pixel 9'), findsAtLeastNWidgets(1));
    expect(find.text('Smart TV'), findsOneWidget);
    expect(find.text('Midnight City'), findsOneWidget);
    expect(find.text('72%'), findsOneWidget);
    expect(find.text('Copy'), findsNWidgets(3));
    expect(find.text('Send'), findsNWidgets(3));

    await tester.tap(find.text('Smart TV'));
    expect(selected, 'tv');

    await tester.tap(find.byIcon(Icons.play_arrow_rounded));
    expect(mediaAction, 'play_pause');

    await tester.tap(find.text('Copy').first);
    expect(copiedText, ring.items.first.text);

    await tester.tap(find.text('Send').first);
    expect(sentText, ring.items.first.text);
  });

  testWidgets('TvHomeScreen renders 4 D-pad controls, wide volume bar, and unpaired overlay',
      (tester) async {
    tester.view.physicalSize = const Size(1280, 720);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final bridge = _FakeTvPlatformBridge();
    addTearDown(bridge.disposeFake);

    await tester.pumpWidget(
      MaterialApp(
        home: TvHomeScreen(
          platformBridge: bridge,
          onSwitchToMobile: () {},
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 50));

    expect(find.text('Prev'), findsOneWidget);
    expect(find.text('Play/Pause'), findsOneWidget);
    expect(find.text('Next'), findsOneWidget);
    expect(find.text('Mute'), findsOneWidget);
    expect(find.text('50%'), findsOneWidget);
    expect(find.text('Pair this TV'), findsOneWidget);

    // D-pad Up increases volume immediately with zero animation
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
    await tester.pump();
    expect(find.text('55%'), findsOneWidget);

    // D-pad Right moves focus to Next instantaneously
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await tester.pump();
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await tester.pump();
    await tester.sendKeyEvent(LogicalKeyboardKey.select);
    await tester.pump();
    expect(find.text('Unmute'), findsOneWidget);
    expect(find.text('Muted'), findsOneWidget);
  });

  testWidgets(
      'EcosystemMeshSheet deduplicates paired peers, collapses/expands categories, and renders with zero overflow at 412x915',
      (tester) async {
    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final tm = ThemeManager();
    await tm.load();

    const pcPeer = DiscoveredPeer(
      deviceId: 'pc-1',
      name: 'moughit',
      deviceType: 'pc',
      host: '192.168.1.6',
      port: 8900,
      fingerprint: 'fp-pc-1',
    );
    const tvPeer = DiscoveredPeer(
      deviceId: 'tv-1',
      name: 'Infiniton 4K Android TV',
      deviceType: 'tv',
      host: '192.168.1.245',
      port: 8900,
      fingerprint: 'fp-tv-1',
    );
    const newUnpairedPeer = DiscoveredPeer(
      deviceId: 'pc-2',
      name: 'Windows-PC',
      deviceType: 'pc',
      host: '192.168.1.99',
      port: 8900,
      fingerprint: 'fp-win-2',
    );

    // Pure dedup check when only already-paired peers are discovered
    expect(
      EcosystemMeshSheet.filterUnpairedDiscoveredPeers(
        discoveredPeers: const [pcPeer, tvPeer],
        pcPeer: pcPeer,
        tvPeer: tvPeer,
      ),
      isEmpty,
    );

    Widget buildSheet(List<DiscoveredPeer> discovered) => MaterialApp(
          theme: ThemeData.dark(useMaterial3: true),
          home: Scaffold(
            body: EcosystemMeshSheet(
              l10n: const EcosystemL10n(AppLocale.en),
              publicKey: 'ed25519_0123456789abcdef8f4c',
              themeManager: tm,
              pcPeer: pcPeer,
              tvPeer: tvPeer,
              discoveredPeers: discovered,
              pcAuthenticated: true,
              tvAuthenticated: true,
              trustedWifiOnly: true,
              currentSsid: 'HomeWiFi',
              networkAllowed: true,
              onPairManual: () {},
              onRescanMdns: () async {},
              onConnectAndPairPeer: (_) async {},
              onSetTrustedWifiOnly: (_) async => null,
              onAddTrustedWifiSsid: (_) async => null,
              onRemoveTrustedWifiSsid: (_) async => null,
              onToggleUniversalControl: (v) async =>
                  (optIn: v, accEnabled: false),
              onToggleCamera: () async {},
              onFlipCameraLens: () {},
              onToggleMic: () async {},
              onToggleAudioReceive: () async {},
              onOpenSidecar: () {},
              onSnapPhotoToPc: () async {},
              onScanDocToPc: () async {},
              onRequestCallAutoPause: () async => true,
              onSwitchToTv: () {},
              onActivateScene: (_) async {},
              onOpenNotificationSettings: () {},
              onRequestKeepAlive: () {},
            ),
          ),
        );

    // 1. Only paired peers discovered -> NO DISCOVERED ON WI-FI section & zero duplicates
    await tester.pumpWidget(buildSheet(const [pcPeer, tvPeer]));
    await tester.pumpAndSettle();

    expect(find.text('2 connected · Trusted LAN'), findsOneWidget);
    expect(find.text('Sync On · System · Dynamic'), findsOneWidget);
    expect(find.text('moughit'), findsOneWidget);
    expect(find.text('Infiniton 4K Android TV'), findsOneWidget);
    expect(find.byKey(const Key('mesh_discovered_section')), findsNothing);
    expect(find.byKey(const Key('mesh_color_swatches')), findsNothing);
    expect(find.text('PC Webcam'), findsNothing);

    // 2. Include an unpaired peer -> only the new peer shows under DISCOVERED ON WI-FI
    await tester.pumpWidget(buildSheet(const [pcPeer, tvPeer, newUnpairedPeer]));
    await tester.pumpAndSettle();

    expect(find.text('moughit'), findsOneWidget);
    expect(find.text('Infiniton 4K Android TV'), findsOneWidget);
    expect(find.byKey(const Key('mesh_discovered_section')), findsOneWidget);
    expect(find.text('Windows-PC'), findsOneWidget);

    // 3. Expand all remaining categories & confirm zero overflow at 412x915
    await tester.tap(find.byKey(const Key('mesh_cat_appearance')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('mesh_color_swatches')), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('mesh_cat_continuity')));
    await tester.tap(find.byKey(const Key('mesh_cat_continuity')));
    await tester.pumpAndSettle();
    expect(find.text('PC Webcam'), findsOneWidget);
    expect(find.text('Sidecar Display'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('mesh_cat_scenes')));
    await tester.tap(find.byKey(const Key('mesh_cat_scenes')));
    await tester.pumpAndSettle();
    expect(find.text('Keep Alive'), findsOneWidget);

    expect(tester.takeException(), isNull);

    // 4. Collapse Devices & Network
    await tester.ensureVisible(find.byKey(const Key('mesh_cat_devices')));
    await tester.tap(find.byKey(const Key('mesh_cat_devices')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('mesh_rescan_mdns_btn')), findsNothing);
  });

  testWidgets(
      'MobileHomeScreen sub-views render genuine floating frosted pill dock with scrim and bottom clearance at 412x915',
      (tester) async {
    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    tester.view.viewPadding = const FakeViewPadding(bottom: 24);
    tester.view.padding = const FakeViewPadding(bottom: 24);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetViewPadding);
    addTearDown(tester.view.resetPadding);

    final bridge = _FakeTvPlatformBridge();
    addTearDown(bridge.disposeFake);

    await tester.pumpWidget(
      MaterialApp(
        theme: ThemeData.dark(useMaterial3: true),
        home: MobileHomeScreen(
          platformBridge: bridge,
          onSwitchToTv: () {},
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));

    // Enter TV Remote sub-view from OneHandedHomeSheet
    final remoteBtn = find.text('Remote');
    await tester.ensureVisible(remoteBtn);
    await tester.tap(remoteBtn);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 200));

    // Floating dock & gradient scrim exist
    final dockFinder = find.byKey(const Key('floating_nav_dock'));
    final scrimFinder = find.byKey(const Key('floating_dock_scrim'));
    expect(dockFinder, findsOneWidget);
    expect(scrimFinder, findsOneWidget);

    // Real frosted glass structure: ClipRRect + BackdropFilter inside dock
    expect(
      find.descendant(of: dockFinder, matching: find.byType(ClipRRect)),
      findsWidgets,
    );
    expect(
      find.descendant(of: dockFinder, matching: find.byType(BackdropFilter)),
      findsOneWidget,
    );

    // Centered floating pill with visible side canvas and 16 + bottomInset (24) = 40px float
    final dockRect = tester.getRect(dockFinder);
    expect(dockRect.left, greaterThan(40));
    expect(dockRect.right, lessThan(372));
    expect((915.0 - dockRect.bottom - 40.0).abs(), lessThan(2.0));

    // Scrollable RemoteScreen viewport runs underneath the floating dock
    final scrollFinder = find.descendant(
      of: find.byType(IndexedStack),
      matching: find.byType(SingleChildScrollView),
    );
    expect(scrollFinder, findsAtLeastNWidgets(1));
    final remoteRect = tester.getRect(scrollFinder.first);
    expect(remoteRect.bottom, greaterThan(dockRect.top));

    expect(tester.takeException(), isNull);

    // Switch to PC Touchpad and Files tabs via top controls & dock -> zero overflow
    await tester.tap(find.text('PC'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 200));
    expect(tester.takeException(), isNull);

    await tester.tap(find.byTooltip('Shared Files'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 200));
    expect(tester.takeException(), isNull);

    // Cleanly unmount so background state is disposed
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump();
  });

  testWidgets('WebcamPreviewScreen renders idle controls cleanly at 412x915',
      (tester) async {
    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final bridge = _FakeTvPlatformBridge();
    addTearDown(bridge.disposeFake);

    await tester.pumpWidget(
      MaterialApp(
        theme: ThemeData.dark(useMaterial3: true),
        home: WebcamPreviewScreen(platformBridge: bridge),
      ),
    );
    await tester.pump();

    expect(find.text('PC Webcam'), findsOneWidget);
    expect(find.text('Start Webcam'), findsOneWidget);
    expect(find.text('Share Mic (Pixel_Mic)'), findsOneWidget);
    expect(find.text('720p30'), findsOneWidget);
    expect(find.text('1080p30'), findsOneWidget);
    expect(find.text('Back'), findsOneWidget);

    await tester.tap(find.text('Back'));
    await tester.pump();
    expect(find.text('Front'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });
}
