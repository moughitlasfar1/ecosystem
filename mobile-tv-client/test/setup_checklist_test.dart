import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ecosystem_mobile_tv_client/core/l10n.dart';
import 'package:ecosystem_mobile_tv_client/core/protocol.dart';
import 'package:ecosystem_mobile_tv_client/mobile/widgets/ecosystem_mesh_sheet.dart';
import 'package:ecosystem_mobile_tv_client/mobile/widgets/setup_checklist_card.dart';

void main() {
  test('shouldShowPhoneChecklist hides when required steps complete and ignores optional extras', () {
    // Incomplete: unpaired
    expect(
      shouldShowPhoneChecklist(
        hasPairedDevice: false,
        batteryUnrestricted: true,
        notificationsGranted: true,
        dismissed: false,
      ),
      isTrue,
    );

    // Incomplete: battery optimization active
    expect(
      shouldShowPhoneChecklist(
        hasPairedDevice: true,
        batteryUnrestricted: false,
        notificationsGranted: true,
        dismissed: false,
      ),
      isTrue,
    );

    // Complete: all required done -> auto-hide even though optional extras aren't enabled
    expect(
      shouldShowPhoneChecklist(
        hasPairedDevice: true,
        batteryUnrestricted: true,
        notificationsGranted: true,
        dismissed: false,
      ),
      isFalse,
    );

    // Dismissed -> stays hidden
    expect(
      shouldShowPhoneChecklist(
        hasPairedDevice: false,
        batteryUnrestricted: false,
        notificationsGranted: false,
        dismissed: true,
      ),
      isFalse,
    );

    // Force reopened from Mesh sheet -> always shown
    expect(
      shouldShowPhoneChecklist(
        hasPairedDevice: true,
        batteryUnrestricted: true,
        notificationsGranted: true,
        dismissed: true,
        forceOpen: true,
      ),
      isTrue,
    );
  });

  test('shouldShowTvChecklist hides once paired, notification listener, and accessibility are enabled', () {
    expect(
      shouldShowTvChecklist(
        isPaired: true,
        notifAccessEnabled: false,
        accessibilityEnabled: true,
        dismissed: false,
      ),
      isTrue,
    );
    expect(
      shouldShowTvChecklist(
        isPaired: true,
        notifAccessEnabled: true,
        accessibilityEnabled: true,
        dismissed: false,
      ),
      isFalse,
    );
    expect(
      shouldShowTvChecklist(
        isPaired: false,
        notifAccessEnabled: false,
        accessibilityEnabled: false,
        dismissed: true,
      ),
      isFalse,
    );
    expect(
      shouldShowTvChecklist(
        isPaired: true,
        notifAccessEnabled: true,
        accessibilityEnabled: true,
        dismissed: true,
        forceOpen: true,
      ),
      isTrue,
    );
  });

  testWidgets('PhoneSetupChecklistCard renders 3 steps cleanly at 412x915 and fires callbacks', (tester) async {
    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    var dismissed = false;
    var pairTapped = false;
    var batteryTapped = false;
    var notifTapped = false;
    var notifAccessTapped = false;
    var accessibilityTapped = false;

    await tester.pumpWidget(
      MaterialApp(
        theme: ThemeData.dark(useMaterial3: true),
        home: Scaffold(
          body: Padding(
            padding: const EdgeInsets.all(16),
            child: PhoneSetupChecklistCard(
              hasPairedDevice: false,
              discoveredPeers: const [
                DiscoveredPeer(
                  deviceId: 'pc-1',
                  name: 'CachyOS',
                  deviceType: 'pc',
                  host: '192.168.1.6',
                  port: 8900,
                  fingerprint: 'fp-1',
                ),
              ],
              batteryUnrestricted: false,
              notificationsGranted: false,
              notifAccessEnabled: false,
              accessibilityEnabled: false,
              onPairManual: () => pairTapped = true,
              onPairPeer: (_) {},
              onRequestBatteryUnrestricted: () => batteryTapped = true,
              onRequestNotifications: () => notifTapped = true,
              onOpenNotificationAccess: () => notifAccessTapped = true,
              onOpenAccessibility: () => accessibilityTapped = true,
              onDismiss: () => dismissed = true,
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 250));

    expect(find.text('Quick Setup'), findsOneWidget);
    expect(find.text('0/2 ready'), findsOneWidget);
    expect(find.text('Optional'), findsOneWidget);
    expect(tester.takeException(), isNull);

    await tester.tap(find.byKey(const Key('phone_setup_pair_btn')));
    await tester.tap(find.byKey(const Key('phone_setup_battery_btn')));
    await tester.tap(find.byKey(const Key('phone_setup_notif_btn')));
    await tester.tap(find.byKey(const Key('phone_setup_notif_access_btn')));
    await tester.tap(find.byKey(const Key('phone_setup_accessibility_btn')));
    await tester.tap(find.byKey(const Key('phone_setup_dismiss_btn')));
    await tester.pump();

    expect(pairTapped, isTrue);
    expect(batteryTapped, isTrue);
    expect(notifTapped, isTrue);
    expect(notifAccessTapped, isTrue);
    expect(accessibilityTapped, isTrue);
    expect(dismissed, isTrue);
  });

  testWidgets('TvSetupChecklistOverlay renders 3 steps and fires Settings and Skip/Done callbacks', (tester) async {
    tester.view.physicalSize = const Size(1280, 720);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    var dismissed = false;
    var mediaSettingsTapped = false;
    var remoteSettingsTapped = false;

    await tester.pumpWidget(
      MaterialApp(
        theme: ThemeData.dark(useMaterial3: true),
        home: Scaffold(
          body: TvSetupChecklistOverlay(
            isPaired: false,
            notifAccessEnabled: false,
            accessibilityEnabled: false,
            pinDisplay: '482 913',
            fingerprint: 'ed25519abcdef1234567890',
            pairingRemainingSecs: 90,
            pairingOpen: true,
            onPairByIpPin: () {},
            onOpenNotificationSettings: () => mediaSettingsTapped = true,
            onOpenAccessibilitySettings: () => remoteSettingsTapped = true,
            onDismiss: () => dismissed = true,
          ),
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 250));

    expect(find.text('Pair this TV'), findsOneWidget);
    expect(find.text('1. Pair with PC or Phone'), findsOneWidget);
    expect(find.text('2. Media & Seek Access'), findsOneWidget);
    expect(find.text('3. Global Remote Control'), findsOneWidget);
    expect(find.text('0/3 ready'), findsOneWidget);
    expect(tester.takeException(), isNull);

    await tester.tap(find.byKey(const Key('tv_setup_media_btn')));
    await tester.tap(find.byKey(const Key('tv_setup_remote_btn')));
    await tester.tap(find.byKey(const Key('tv_setup_dismiss_btn')));
    await tester.pump();

    expect(mediaSettingsTapped, isTrue);
    expect(remoteSettingsTapped, isTrue);
    expect(dismissed, isTrue);
  });

  testWidgets('EcosystemMeshSheet exposes Setup Checklist row under Devices & Network', (tester) async {
    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    var checklistOpened = false;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: EcosystemMeshSheet(
            l10n: const EcosystemL10n(AppLocale.en),
            publicKey: 'ed25519_0123456789abcdef8f4c',
            onPairManual: () {},
            onRescanMdns: () async {},
            onConnectAndPairPeer: (_) async {},
            onSetTrustedWifiOnly: (_) async => null,
            onAddTrustedWifiSsid: (_) async => null,
            onRemoveTrustedWifiSsid: (_) async => null,
            onToggleUniversalControl: (v) async => (optIn: v, accEnabled: false),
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
            onOpenSetupChecklist: () => checklistOpened = true,
          ),
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 250));

    expect(find.byKey(const Key('mesh_setup_checklist_btn')), findsOneWidget);
    await tester.tap(find.byKey(const Key('mesh_setup_checklist_btn')));
    await tester.pump();
    expect(checklistOpened, isTrue);
  });
}
