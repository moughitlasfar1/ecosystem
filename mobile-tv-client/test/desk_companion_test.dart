import 'dart:async';
import 'dart:typed_data';

import 'package:ecosystem_mobile_tv_client/core/protocol.dart';
import 'package:ecosystem_mobile_tv_client/core/ws_client.dart';
import 'package:ecosystem_mobile_tv_client/mobile/desk_companion_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';

class _FakeWs extends EcosystemWsClient {
  final List<EcosystemMessage> sent = [];
  @override
  bool send(EcosystemMessage message) {
    sent.add(message);
    return true;
  }
}

void main() {
  setUp(() {
    SharedPreferences.setMockInitialValues({});
  });

  testWidgets('Desk Companion launches apps, sends keyboard text, confirms power, and sends signature PNG',
      (tester) async {
    final ws = _FakeWs();
    final sent = <EcosystemMessage>[];
    final captureCtrl = StreamController<Map<String, dynamic>>.broadcast();
    final apps = [
      const DeskAppItem(
        desktopId: 'org.kde.dolphin.desktop',
        name: 'Dolphin',
        execHint: 'dolphin',
      ),
    ];

    await tester.binding.setSurfaceSize(const Size(960, 540));
    addTearDown(() async {
      await tester.binding.setSurfaceSize(null);
      await captureCtrl.close();
    });

    await tester.pumpWidget(
      MaterialApp(
        home: DeskCompanionScreen(
          deviceId: 'phone-test',
          pcWs: ws,
          pcConnected: true,
          initialApps: apps,
          captureResultStream: captureCtrl.stream,
          onSendMessage: (msg, {required String target}) async {
            sent.add(msg);
            return true;
          },
          signatureEncoderOverride: (_, __, ___) async => Uint8List.fromList(
            [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0],
          ),
        ),
      ),
    );
    await tester.pump();

    // App dock launch
    await tester.tap(find.byKey(const Key('desk_app_org.kde.dolphin.desktop')));
    await tester.pump();
    expect(
      sent.any((m) =>
          m.type == 'desk_app_launch' &&
          m.fields['desktop_id'] == 'org.kde.dolphin.desktop'),
      isTrue,
    );

    // Keyboard tab UTF-8 French AZERTY text
    await tester.tap(find.text('Keys'));
    await tester.pump();
    await tester.enterText(
      find.byKey(const Key('desk_keyboard_field')),
      'Bonjour été ç',
    );
    await tester.tap(find.byKey(const Key('desk_keyboard_send')));
    await tester.pump();
    expect(
      sent.any((m) =>
          m.type == 'text_input' && m.fields['text'] == 'Bonjour été ç'),
      isTrue,
    );

    // Signature pad draw & paste
    await tester.tap(find.text('Sign'));
    await tester.pump();
    await tester.drag(
      find.byKey(const Key('desk_signature_canvas')),
      const Offset(80, 40),
    );
    await tester.pump();
    await tester.tap(find.byKey(const Key('desk_signature_paste')));
    await tester.pumpAndSettle();
    expect(
      sent.any((m) =>
          m.type == 'desk_signature' &&
          m.fields['format'] == 'png' &&
          m.fields['mode'] == 'paste'),
      isTrue,
    );

    // Power action requires confirmation dialog
    await tester.tap(find.byKey(const Key('desk_open_controls')));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.byKey(const Key('desk_power_lock')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('desk_power_lock')));
    await tester.pumpAndSettle();
    expect(find.text('Lock PC?'), findsOneWidget);
    await tester.tap(find.text('Lock'));
    await tester.pumpAndSettle();
    expect(
      sent.any((m) => m.type == 'desk_power' && m.fields['action'] == 'lock'),
      isTrue,
    );

    // Capture result updates REC indicator
    captureCtrl.add({
      'action': 'record_start',
      'ok': true,
      'recording': true,
      'message': 'Recording started',
    });
    await tester.pump();
    await tester.pump();
    expect(find.text('REC'), findsOneWidget);
  });
}
