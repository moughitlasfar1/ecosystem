import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ecosystem_mobile_tv_client/core/protocol.dart';
import 'package:ecosystem_mobile_tv_client/core/ws_client.dart';
import 'package:ecosystem_mobile_tv_client/mobile/remote_screen.dart';

class _FakeWsClient extends EcosystemWsClient {
  final List<EcosystemMessage> sent = [];

  @override
  void send(EcosystemMessage message) {
    sent.add(message);
  }
}

void main() {
  testWidgets(
      'RemoteScreen renders Arabic TV Now Playing card and handles TV media actions',
      (tester) async {
    final ws = _FakeWsClient();
    final controls = <(String, double?)>[];

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: RemoteScreen(
            deviceId: 'phone-test',
            wsClient: ws,
            tvMedia: const {
              'target': 'tv',
              'player': 'YouTube',
              'status': 'playing',
              'title': 'من شاب نايم فالزنقة لاقوى مهووس بالشخصية',
              'artist': 'AniKaju',
              'volume': 0.26,
              'muted': false,
              'position_ms': 125000,
            },
            onControlTvMedia: (action, {volume}) =>
                controls.add((action, volume)),
          ),
        ),
      ),
    );
    await tester.pump();

    expect(find.text('PLAYING'), findsOneWidget);
    expect(find.text('YouTube · 2:05'), findsOneWidget);
    expect(find.text('من شاب نايم فالزنقة لاقوى مهووس بالشخصية'), findsOneWidget);
    expect(find.text('AniKaju'), findsOneWidget);
    expect(find.text('26%'), findsOneWidget);

    await tester.tap(find.byIcon(Icons.pause_rounded));
    await tester.pump();
    expect(controls, [('play_pause', null)]);

    await tester.tap(find.byIcon(Icons.volume_up_rounded));
    await tester.pump();
    expect(controls.last, ('volume_mute', null));
    expect(find.byKey(const Key('smart_volume_bar')), findsOneWidget);
    expect(find.text('VOL'), findsNothing);
    expect(find.text('Mute'), findsNothing);
    expect(find.text('Power'), findsOneWidget);
    expect(find.text('Voice'), findsOneWidget);
    expect(find.text('Menu'), findsOneWidget);
    expect(find.text('Input'), findsOneWidget);
    expect(find.text('CH'), findsOneWidget);
  });

  testWidgets('RemoteScreen hides CH pill on PC target and supports SmartVolumeBar hold & throttle',
      (tester) async {
    final ws = _FakeWsClient();
    final controls = <(String, double?)>[];

    Widget buildWith({
      String target = 'pc',
      double vol = 0.25,
    }) {
      return MaterialApp(
        home: Scaffold(
          body: RemoteScreen(
            deviceId: 'phone-test',
            wsClient: ws,
            target: target,
            tvMedia: {
              'target': target,
              'player': target == 'pc' ? 'Spotify' : 'YouTube',
              'status': 'playing',
              'title': 'Track A',
              'volume': vol,
              'muted': false,
            },
            onControlTvMedia: (action, {volume}) =>
                controls.add((action, volume)),
          ),
        ),
      );
    }

    await tester.pumpWidget(buildWith(target: 'pc', vol: 0.25));
    await tester.pump();

    expect(find.text('CH'), findsNothing);
    expect(find.text('VOL'), findsNothing);
    expect(find.byKey(const Key('smart_volume_bar')), findsOneWidget);
    expect(find.text('25%'), findsOneWidget);

    // Step tap down / up
    await tester.tap(find.byKey(const Key('smart_vol_down')));
    await tester.pump();
    expect(controls.last, ('volume_down', null));

    await tester.tap(find.byKey(const Key('smart_vol_up')));
    await tester.pump();
    expect(controls.last, ('volume_up', null));

    // Step long-press 120ms periodic repeat and release
    controls.clear();
    final upFinder = find.byKey(const Key('smart_vol_up'));
    final stepGesture = await tester.startGesture(tester.getCenter(upFinder));
    await tester.pump(const Duration(milliseconds: 550)); // enter long-press
    await tester.pump(const Duration(milliseconds: 300)); // ~2 periodic ticks
    final heldCount = controls.where((e) => e.$1 == 'volume_up').length;
    expect(heldCount, greaterThanOrEqualTo(2));
    await stepGesture.up();
    await tester.pump(const Duration(milliseconds: 200));
    expect(controls.where((e) => e.$1 == 'volume_up').length, heldCount);

    // Slider throttle (100ms) + convergence release (< 0.02)
    controls.clear();
    final sliderFinder = find.byKey(const Key('smart_vol_slider'));
    final box = tester.getRect(sliderFinder);
    final drag = await tester.startGesture(Offset(box.left + box.width * 0.25, box.center.dy));
    await drag.moveTo(Offset(box.left + box.width * 0.75, box.center.dy));
    await tester.pump(const Duration(milliseconds: 30));
    await drag.moveTo(Offset(box.left + box.width * 0.78, box.center.dy));
    await tester.pump(const Duration(milliseconds: 30));
    final midCount = controls.where((e) => e.$1 == 'set_volume').length;
    expect(midCount, lessThanOrEqualTo(1));

    await tester.pump(const Duration(milliseconds: 110));
    await drag.up();
    await tester.pump();

    final draggedPctText =
        (tester.widget<Text>(find.byKey(const Key('smart_vol_label'))).data ?? '');
    expect(draggedPctText, isNot('25%'));

    // Non-convergent server echo keeps optimistic label
    await tester.pumpWidget(buildWith(target: 'pc', vol: 0.40));
    await tester.pump();
    expect(
      tester.widget<Text>(find.byKey(const Key('smart_vol_label'))).data,
      draggedPctText,
    );

    // Convergent server echo within < 0.02 releases optimistic drag state
    final sentVol = controls.lastWhere((e) => e.$1 == 'set_volume').$2!;
    final converged = (sentVol - 0.01).clamp(0.0, 1.0);
    await tester.pumpWidget(buildWith(target: 'pc', vol: converged));
    await tester.pump();
    expect(
      find.text('${(converged * 100).round()}%'),
      findsOneWidget,
    );
  });

  testWidgets('RemoteScreen sends OK tap vs long_press and repeats DpadUp while held',
      (tester) async {
    final ws = _FakeWsClient();

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: RemoteScreen(
            deviceId: 'phone-test',
            wsClient: ws,
          ),
        ),
      ),
    );
    await tester.pump();

    final okFinder = find.text('OK');
    await tester.ensureVisible(okFinder);
    await tester.tap(okFinder);
    await tester.pump();

    expect(ws.sent.length, 1);
    expect(ws.sent.first.type, 'key_action');
    expect(ws.sent.first.fields['key'], 'DpadCenter');
    expect(ws.sent.first.fields['long_press'], isNull);

    await tester.longPress(okFinder);
    await tester.pump(const Duration(milliseconds: 200));
    expect(ws.sent.length, 2);
    expect(ws.sent.last.fields['key'], 'DpadCenter');
    expect(ws.sent.last.fields['long_press'], isTrue);

    // Clear inline long-press feedback timer cleanly
    await tester.pump(const Duration(seconds: 2));

    ws.sent.clear();
    final upFinder = find.bySemanticsLabel('D-pad Up');
    await tester.ensureVisible(upFinder);
    final gesture = await tester.startGesture(tester.getCenter(upFinder));
    await tester.pump();
    expect(ws.sent.length, 1);
    expect(ws.sent.first.fields['key'], 'DpadUp');

    await tester.pump(const Duration(milliseconds: 650));
    final countWhileHeld = ws.sent.length;
    expect(countWhileHeld, greaterThanOrEqualTo(3));

    await gesture.up();
    await tester.pump(const Duration(milliseconds: 300));
    expect(ws.sent.length, countWhileHeld);
  });

  testWidgets(
      'RemoteScreen TV Voice Search panel supports Arabic submission and PC Mic trigger',
      (tester) async {
    final ws = _FakeWsClient();
    final pcMessages = <EcosystemMessage>[];

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: RemoteScreen(
            deviceId: 'phone-test',
            wsClient: ws,
            pcConnected: true,
            onSendPcVoiceMessage: pcMessages.add,
          ),
        ),
      ),
    );
    await tester.pump();

    await tester.tap(find.byIcon(Icons.mic_rounded).first);
    await tester.pump();

    expect(find.text('Auto (Closest)'), findsOneWidget);
    expect(find.text('Phone Mic'), findsOneWidget);
    expect(find.text('PC Mic'), findsOneWidget);
    expect(find.text('AR'), findsOneWidget);

    await tester.enterText(find.byType(TextField), 'عالم الحيوان');
    await tester.pump();
    await tester.tap(find.byIcon(Icons.search_rounded));
    await tester.pump();

    expect(ws.sent.length, 1);
    expect(ws.sent.first.type, 'tv_voice_search');
    expect(ws.sent.first.fields['action'], 'submit');
    expect(ws.sent.first.fields['query'], 'عالم الحيوان');

    await tester.tap(find.text('PC Mic'));
    await tester.pump();
    await tester.tap(find.byKey(const Key('voice_capture_btn')));
    await tester.pump();

    expect(pcMessages.length, 1);
    expect(pcMessages.first.type, 'tv_voice_search');
    expect(pcMessages.first.fields['action'], 'start_pc_mic');

    // Advance past 2s feedback toast timer
    await tester.pump(const Duration(seconds: 3));
  });
}
