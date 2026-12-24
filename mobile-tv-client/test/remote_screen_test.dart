import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ecosystem_mobile_tv_client/core/protocol.dart';
import 'package:ecosystem_mobile_tv_client/core/ws_client.dart';
import 'package:ecosystem_mobile_tv_client/mobile/remote_screen.dart';
import 'package:ecosystem_mobile_tv_client/mobile/touchpad_screen.dart';

class _FakeWsClient extends EcosystemWsClient {
  final List<EcosystemMessage> sent = [];
  bool allowSend = true;

  @override
  bool send(EcosystemMessage message) {
    if (!allowSend) return false;
    sent.add(message);
    return true;
  }
}

void main() {
  testWidgets(
      'Unified Media Player Card renders Arabic metadata, slim progress, single transport row, and symmetrical VOL/CH deck',
      (tester) async {
    final ws = _FakeWsClient();
    final tvControls = <(String, double?)>[];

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
              'duration_ms': 250000,
            },
            onControlTvMedia: (action, {volume, positionMs}) =>
                tvControls.add((action, volume)),
          ),
        ),
      ),
    );
    await tester.pump();

    // Unified player card + no duplicate transport controls or legacy SmartVolumeBar
    expect(find.byKey(const Key('unified_media_player_card')), findsOneWidget);
    expect(find.byKey(const Key('unified_media_progress')), findsOneWidget);
    expect(find.byKey(const Key('smart_volume_bar')), findsNothing);
    expect(find.text('PLAYING'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byKey(const Key('unified_media_player_card')),
        matching: find.text('YouTube'),
      ),
      findsOneWidget,
    );
    expect(find.text('2:05'), findsOneWidget);
    expect(find.text('4:10'), findsOneWidget);
    final titleText = tester.widget<Text>(
      find.text('من شاب نايم فالزنقة لاقوى مهووس بالشخصية'),
    );
    expect(titleText.maxLines, 1);
    expect(find.text('AniKaju'), findsOneWidget);
    expect(find.text('26%'), findsOneWidget);

    // Calm 3-control playback row + overflow menu (no inline rewind/ffwd/stop clutter)
    expect(find.byKey(const Key('media_btn_prev')), findsOneWidget);
    expect(find.byKey(const Key('media_btn_play_pause')), findsOneWidget);
    expect(find.byKey(const Key('media_btn_next')), findsOneWidget);
    expect(find.byKey(const Key('media_btn_more')), findsOneWidget);
    expect(find.byKey(const Key('media_btn_rewind')), findsNothing);
    expect(find.byKey(const Key('media_btn_ffwd')), findsNothing);
    expect(find.byKey(const Key('media_btn_stop')), findsNothing);

    await tester.tap(find.byKey(const Key('media_btn_play_pause')));
    await tester.pump();
    expect(tvControls, [('play_pause', null)]);

    await tester.tap(find.byKey(const Key('media_btn_next')));
    await tester.pump();
    expect(tvControls.last, ('next', null));

    // Stop is tucked cleanly inside the overflow menu
    await tester.tap(find.byKey(const Key('media_btn_more')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('media_action_stop')));
    await tester.pumpAndSettle();
    expect(tvControls.last, ('stop', null));

    // Symmetrical Left VOL Pill | Center D-Pad OK | Right CH Pill
    final volBox = tester.getRect(find.byKey(const Key('vol_pill')));
    final okBox = tester.getRect(find.text('OK'));
    final chBox = tester.getRect(find.byKey(const Key('ch_pill')));
    expect(volBox.right, lessThan(okBox.left));
    expect(okBox.right, lessThan(chBox.left));

    expect(find.text('VOL'), findsOneWidget);
    expect(find.text('TV'), findsOneWidget);
    expect(find.text('CH'), findsOneWidget);

    // Minimal top action row: Power, Voice, Input, More (Menu moved into More sheet)
    expect(find.text('Power'), findsOneWidget);
    expect(find.text('Voice'), findsOneWidget);
    expect(find.text('Input'), findsOneWidget);
    expect(find.text('More'), findsOneWidget);
    expect(find.text('Menu'), findsNothing);

    // Noisy helper caption removed
    expect(
      find.text('Tap VOL badge to switch TV/PC/Phone · Hold buttons to repeat'),
      findsNothing,
    );

    // Symmetrical Back and Home pills directly under the D-pad
    final backBox = tester.getRect(find.byKey(const Key('remote_btn_back')));
    final homeBox = tester.getRect(find.byKey(const Key('remote_btn_home')));
    expect(backBox.top, greaterThan(okBox.bottom));
    expect(homeBox.top, greaterThan(okBox.bottom));
    expect((backBox.top - homeBox.top).abs(), lessThan(2.0));
    expect(find.byKey(const Key('remote_type_btn')), findsNothing);
    expect(find.text('123'), findsNothing);
  });

  testWidgets(
      'VOL pill cycles TV -> PC -> PH, routes volume steps, supports 120ms hold-repeat, and CH hides on PC target',
      (tester) async {
    final ws = _FakeWsClient();
    final tvControls = <(String, double?)>[];
    final pcControls = <(String, double?)>[];
    final phoneDirections = <int>[];

    Widget buildWith({required String target}) {
      return MaterialApp(
        home: Scaffold(
          body: RemoteScreen(
            deviceId: 'phone-test',
            wsClient: ws,
            target: target,
            tvMedia: const {
              'target': 'tv',
              'player': 'YouTube',
              'status': 'playing',
              'title': 'TV Track',
              'volume': 0.25,
            },
            pcMedia: const {
              'target': 'pc',
              'player': 'Spotify',
              'status': 'playing',
              'title': 'PC Track',
              'volume': 0.60,
            },
            onControlTvMedia: (action, {volume, positionMs}) =>
                tvControls.add((action, volume)),
            onControlPcMedia: (action, {volume, positionMs}) =>
                pcControls.add((action, volume)),
            onControlPhoneVolume: phoneDirections.add,
          ),
        ),
      );
    }

    await tester.pumpWidget(buildWith(target: 'tv'));
    await tester.pump();

    expect(find.byKey(const Key('vol_pill')), findsOneWidget);
    expect(find.byKey(const Key('ch_pill')), findsOneWidget);
    expect(find.text('TV'), findsOneWidget);
    expect(find.text('25%'), findsOneWidget);

    // 1. TV target volume up/down
    await tester.tap(find.byKey(const Key('vol_pill_up')));
    await tester.pump();
    expect(tvControls.last, ('volume_up', null));

    // Hold 120ms periodic auto-repeat on vol_pill_up
    tvControls.clear();
    final upFinder = find.byKey(const Key('vol_pill_up'));
    final holdGesture = await tester.startGesture(tester.getCenter(upFinder));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 560)); // initial + 2 ticks
    final heldCount = tvControls.where((e) => e.$1 == 'volume_up').length;
    expect(heldCount, greaterThanOrEqualTo(3));
    await holdGesture.up();
    await tester.pump(const Duration(milliseconds: 200));
    expect(tvControls.where((e) => e.$1 == 'volume_up').length, heldCount);

    // 2. Tap VOL label -> switches to PC
    await tester.tap(find.byKey(const Key('vol_pill_target')));
    await tester.pump();
    expect(find.text('PC'), findsOneWidget);
    expect(find.text('60%'), findsOneWidget);

    await tester.tap(find.byKey(const Key('vol_pill_down')));
    await tester.pump();
    expect(pcControls.last, ('volume_down', null));

    // Long-press VOL label -> toggles mute on PC
    await tester.longPress(find.byKey(const Key('vol_pill_target')));
    await tester.pump();
    expect(pcControls.last, ('volume_mute', null));

    // 3. Tap VOL label -> switches to PH (Local Phone Volume)
    await tester.tap(find.byKey(const Key('vol_pill_target')));
    await tester.pump();
    expect(find.text('PH'), findsOneWidget);

    await tester.tap(find.byKey(const Key('vol_pill_up')));
    await tester.pump();
    await tester.tap(find.byKey(const Key('vol_pill_down')));
    await tester.pump();
    expect(phoneDirections, [1, -1]);

    // 4. Switching deck target to 'pc' hides CH pill cleanly while keeping VOL pill
    await tester.pumpWidget(buildWith(target: 'pc'));
    await tester.pump();
    expect(find.byKey(const Key('ch_pill')), findsNothing);
    expect(find.byKey(const Key('vol_pill')), findsOneWidget);
    expect(find.text('PC Track'), findsOneWidget);
  });

  testWidgets(
      'RemoteScreen sends OK tap vs long_press and repeats DpadUp while held',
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

    await tester.pump(const Duration(seconds: 3));
  });

  testWidgets(
      'RemoteScreen TV Keyboard Bar sends UTF-8 text_input and Voice target chip sets app_hint',
      (tester) async {
    final ws = _FakeWsClient();

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: RemoteScreen(
            deviceId: 'phone-test',
            wsClient: ws,
            target: 'tv',
          ),
        ),
      ),
    );
    await tester.pump();

    // 1. Open More / Keypad sheet and toggle TV Keyboard Bar via Type button
    expect(find.byKey(const Key('tv_keyboard_bar')), findsNothing);
    await tester.ensureVisible(find.byKey(const Key('remote_btn_more')));
    await tester.tap(find.byKey(const Key('remote_btn_more')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('remote_more_sheet')), findsOneWidget);

    // Send a digit from the numpad inside More sheet (keeps sheet open)
    await tester.tap(find.text('5'));
    await tester.pump();
    expect(ws.sent.last.type, 'key_action');
    expect(ws.sent.last.fields['key'], 'Num5');
    expect(find.byKey(const Key('remote_more_sheet')), findsOneWidget);

    // Open keyboard via Type inside More sheet
    await tester.tap(find.byKey(const Key('remote_more_type')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('tv_keyboard_bar')), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('tv_keyboard_field')));
    await tester.enterText(
      find.byKey(const Key('tv_keyboard_field')),
      'بحث في يوتيوب',
    );
    await tester.pump();
    await tester.ensureVisible(find.byKey(const Key('tv_keyboard_send')));
    await tester.tap(find.byKey(const Key('tv_keyboard_send')));
    await tester.pump();

    expect(ws.sent.last.type, 'text_input');
    expect(ws.sent.last.fields['text'], 'بحث في يوتيوب');
    expect(ws.sent.last.fields['target'], 'tv');

    // Enter sends text ending in newline
    await tester.ensureVisible(find.byKey(const Key('tv_keyboard_field')));
    await tester.enterText(find.byKey(const Key('tv_keyboard_field')), 'hello');
    await tester.pump();
    await tester.ensureVisible(find.byKey(const Key('tv_keyboard_enter')));
    await tester.tap(find.byKey(const Key('tv_keyboard_enter')));
    await tester.pump();
    expect(ws.sent.last.type, 'text_input');
    expect(ws.sent.last.fields['text'], 'hello\n');
    expect(ws.sent.last.fields['target'], 'tv');

    // Close keyboard bar via its close button
    await tester.ensureVisible(find.byKey(const Key('tv_keyboard_close')));
    await tester.tap(find.byKey(const Key('tv_keyboard_close')));
    await tester.pump();
    expect(find.byKey(const Key('tv_keyboard_bar')), findsNothing);

    // Verify Menu action inside More sheet
    await tester.ensureVisible(find.byKey(const Key('remote_btn_more')));
    await tester.tap(find.byKey(const Key('remote_btn_more')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('remote_more_menu')));
    await tester.pumpAndSettle();
    expect(ws.sent.last.type, 'key_action');
    expect(ws.sent.last.fields['key'], 'Menu');

    // Scroll back up to top of deck before opening Voice Search panel
    await tester.drag(
      find.byType(SingleChildScrollView).first,
      const Offset(0, 600),
    );
    await tester.pump();

    // 2. Open Voice Search panel and choose Play Store app target chip
    await tester.ensureVisible(find.byIcon(Icons.mic_rounded).first);
    await tester.tap(find.byIcon(Icons.mic_rounded).first);
    await tester.pump();
    await tester.ensureVisible(find.byKey(const Key('voice_target_playstore')));
    await tester.tap(find.byKey(const Key('voice_target_playstore')));
    await tester.pump();
    await tester.ensureVisible(find.byType(TextField));
    await tester.enterText(find.byType(TextField), 'stremio');
    await tester.pump();
    final searchBtn = find.ancestor(
      of: find.byIcon(Icons.search_rounded),
      matching: find.byType(FilledButton),
    );
    await tester.ensureVisible(searchBtn);
    await tester.tap(searchBtn);
    await tester.pump();

    expect(ws.sent.last.type, 'tv_voice_search');
    expect(ws.sent.last.fields['action'], 'submit');
    expect(ws.sent.last.fields['query'], 'stremio');
    expect(ws.sent.last.fields['app_hint'], 'playstore');
  });

  testWidgets(
      'RemoteScreen Mouse mode emits TV mouse_move, mouse_click, and mouse_hide',
      (tester) async {
    final ws = _FakeWsClient();

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: RemoteScreen(
            deviceId: 'phone-test',
            wsClient: ws,
            target: 'tv',
          ),
        ),
      ),
    );
    await tester.pump();

    expect(find.byKey(const Key('remote_mode_dpad')), findsOneWidget);
    expect(find.byKey(const Key('remote_mode_mouse')), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('remote_mode_mouse')));
    await tester.tap(find.byKey(const Key('remote_mode_mouse')));
    await tester.pump();

    expect(find.byKey(const Key('remote_mouse_pad')), findsOneWidget);
    expect(find.byKey(const Key('remote_mouse_left')), findsOneWidget);
    expect(find.byKey(const Key('remote_mouse_right')), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('remote_mouse_pad')));
    await tester.drag(
      find.byKey(const Key('remote_mouse_pad')),
      const Offset(24, -12),
    );
    await tester.pump(const Duration(milliseconds: 50));

    final moves = ws.sent.where((m) => m.type == 'mouse_move').toList();
    expect(moves, isNotEmpty);
    expect(moves.first.fields['target'], 'tv');

    await tester.ensureVisible(find.byKey(const Key('remote_mouse_right')));
    await tester.tap(find.byKey(const Key('remote_mouse_right')));
    await tester.pump();

    expect(ws.sent.last.type, 'mouse_click');
    expect(ws.sent.last.fields['button'], 'right');
    expect(ws.sent.last.fields['state'], 'click');
    expect(ws.sent.last.fields['target'], 'tv');

    await tester.ensureVisible(find.byKey(const Key('remote_mouse_hide')));
    await tester.tap(find.byKey(const Key('remote_mouse_hide')));
    await tester.pump();

    expect(ws.sent.last.type, 'remote_pointer');
    expect(ws.sent.last.fields['action'], 'mouse_hide');
    expect(ws.sent.last.fields['target'], 'tv');
  });

  testWidgets(
      'TouchpadScreen PC | TV toggle routes mouse_move, mouse_click, and scroll to TV',
      (tester) async {
    final pcWs = _FakeWsClient();
    final tvWs = _FakeWsClient();

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SizedBox(
            width: 390,
            height: 700,
            child: TouchpadScreen(
              deviceId: 'phone-test',
              wsClient: pcWs,
              tvWsClient: tvWs,
              pcConnected: true,
              tvConnected: true,
            ),
          ),
        ),
      ),
    );
    await tester.pump();

    // Default PC target sends to pcWs with no target field
    await tester.tap(find.text('Left'));
    await tester.pump();
    expect(pcWs.sent.length, 1);
    expect(pcWs.sent.first.type, 'mouse_click');
    expect(pcWs.sent.first.fields['target'], isNull);
    expect(tvWs.sent, isEmpty);

    // Switch to TV target
    await tester.tap(find.byKey(const Key('touchpad_target_tv')));
    await tester.pump();
    expect(find.text('TV Mouse'), findsOneWidget);
    expect(find.text('Right · Back'), findsOneWidget);

    await tester.drag(find.text('TV Mouse'), const Offset(30, 15));
    await tester.pump(const Duration(milliseconds: 50));

    final tvMoves = tvWs.sent.where((m) => m.type == 'mouse_move').toList();
    expect(tvMoves, isNotEmpty);
    expect(tvMoves.first.fields['target'], 'tv');

    await tester.tap(find.text('Right · Back'));
    await tester.pump();
    expect(tvWs.sent.last.type, 'mouse_click');
    expect(tvWs.sent.last.fields['button'], 'right');
    expect(tvWs.sent.last.fields['target'], 'tv');
    expect(pcWs.sent.length, 1);
  });

  testWidgets(
      'Now Playing slides up/down to collapse, expand, and move between top and bottom',
      (tester) async {
    final ws = _FakeWsClient();
    final tvControls = <(String, double?)>[];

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
              'title': 'Slideable Track',
              'artist': 'Ecosystem',
            },
            onControlTvMedia: (action, {volume, positionMs}) =>
                tvControls.add((action, volume)),
          ),
        ),
      ),
    );
    await tester.pump();

    // Initially expanded at the top (above OK button)
    expect(find.byKey(const Key('unified_media_progress')), findsOneWidget);
    final initialCardRect =
        tester.getRect(find.byKey(const Key('unified_media_player_card')));
    final initialOkRect = tester.getRect(find.text('OK'));
    expect(initialCardRect.bottom, lessThan(initialOkRect.top));

    // Slide UP on card -> collapses Now Playing while keeping Play/Pause interactive
    await tester.fling(
      find.byKey(const Key('now_playing_gesture_detector')),
      const Offset(0, -120),
      900,
    );
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('unified_media_progress')), findsNothing);
    expect(find.byKey(const Key('media_btn_play_pause')), findsOneWidget);
    await tester.tap(find.byKey(const Key('media_btn_play_pause')));
    await tester.pump();
    expect(tvControls, [('play_pause', null)]);

    // Slide DOWN -> expands back at top
    await tester.fling(
      find.byKey(const Key('now_playing_gesture_detector')),
      const Offset(0, 120),
      900,
    );
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('unified_media_progress')), findsOneWidget);

    // Slide DOWN again from expanded top -> moves card to bottom (below OK button)
    await tester.fling(
      find.byKey(const Key('now_playing_gesture_detector')),
      const Offset(0, 120),
      900,
    );
    await tester.pumpAndSettle();
    final bottomCardRect =
        tester.getRect(find.byKey(const Key('unified_media_player_card')));
    final bottomOkRect = tester.getRect(find.text('OK'));
    expect(bottomCardRect.top, greaterThan(bottomOkRect.bottom));

    // Slide UP from expanded bottom -> moves card back to top
    await tester.ensureVisible(find.byKey(const Key('now_playing_gesture_detector')));
    await tester.pump();
    await tester.fling(
      find.byKey(const Key('now_playing_gesture_detector')),
      const Offset(0, -120),
      900,
    );
    await tester.pumpAndSettle();
    final restoredCardRect =
        tester.getRect(find.byKey(const Key('unified_media_player_card')));
    final restoredOkRect = tester.getRect(find.text('OK'));
    expect(restoredCardRect.bottom, lessThan(restoredOkRect.top));
  });

  testWidgets(
      'RemoteScreen sends explicit target on keyboard Backspace/OK and shows offline banner with fallback/reconnect',
      (tester) async {
    final ws = _FakeWsClient()..allowSend = false;
    final dispatched = <(EcosystemMessage, String)>[];
    var reconnectCount = 0;

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: RemoteScreen(
            deviceId: 'phone-test',
            wsClient: ws,
            showKeyboardBar: true,
            isTargetConnected: false,
            onReconnect: () => reconnectCount++,
            onSendMessage: (msg, {required String target}) async {
              dispatched.add((msg, target));
              return target == 'tv';
            },
          ),
        ),
      ),
    );
    await tester.pump();

    expect(find.byKey(const Key('remote_offline_banner')), findsOneWidget);
    await tester.tap(find.byKey(const Key('remote_offline_banner')));
    await tester.pump();
    expect(reconnectCount, 1);

    await tester.ensureVisible(find.byKey(const Key('tv_keyboard_backspace')));
    await tester.pump();
    await tester.tap(find.byKey(const Key('tv_keyboard_backspace')));
    await tester.pump();
    expect(dispatched.isNotEmpty, isTrue);
    expect(dispatched.last.$1.type, 'key_action');
    expect(dispatched.last.$1.fields['key'], 'Backspace');
    expect(dispatched.last.$1.fields['target'], 'tv');
    expect(dispatched.last.$2, 'tv');

    await tester.ensureVisible(find.text('OK'));
    await tester.pump();
    await tester.tap(find.text('OK'));
    await tester.pump();
    expect(dispatched.last.$1.type, 'key_action');
    expect(dispatched.last.$1.fields['key'], 'DpadCenter');
    expect(dispatched.last.$1.fields['target'], 'tv');
  });

  testWidgets(
      'Now Playing seek slider previews onChanged and dispatches seek only onChangeEnd',
      (tester) async {
    final ws = _FakeWsClient();
    final events = <(String, int?)>[];

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: RemoteScreen(
            deviceId: 'phone-test',
            wsClient: ws,
            tvMedia: const {
              'target': 'tv',
              'player': 'YouTube',
              'status': 'paused',
              'title': 'Seekable Track',
              'position_ms': 30000,
              'duration_ms': 180000,
              'can_seek': true,
            },
            onControlTvMedia: (action, {volume, positionMs}) =>
                events.add((action, positionMs)),
          ),
        ),
      ),
    );
    await tester.pump();

    final sliderFinder = find.byKey(const Key('unified_media_progress'));
    expect(sliderFinder, findsOneWidget);
    final slider = tester.widget<Slider>(sliderFinder);
    expect(slider.max, 180000.0);
    expect(find.text('0:30'), findsOneWidget);
    expect(find.text('3:00'), findsOneWidget);

    // Drag preview must NOT dispatch seek yet
    slider.onChanged?.call(90000.0);
    await tester.pump();
    expect(events, isEmpty);
    expect(find.text('1:30'), findsOneWidget);

    // Releasing dispatches seek once with target positionMs
    slider.onChangeEnd?.call(90000.0);
    await tester.pump();
    expect(events, [('seek', 90000)]);
  });

  testWidgets(
      'Now Playing falls back to tap-left rewind / tap-right fast_forward when duration is unknown',
      (tester) async {
    final ws = _FakeWsClient();
    final actions = <String>[];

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
              'title': 'Live Stream',
              'position_ms': 6000,
            },
            onControlTvMedia: (action, {volume, positionMs}) =>
                actions.add(action),
          ),
        ),
      ),
    );
    await tester.pump();

    final barRect = tester.getRect(find.byKey(const Key('unified_media_progress')));
    await tester.tapAt(Offset(barRect.left + 10, barRect.center.dy));
    await tester.pump();
    await tester.tapAt(Offset(barRect.right - 10, barRect.center.dy));
    await tester.pump();

    expect(actions, ['rewind', 'fast_forward']);
  });

  testWidgets(
      'Redesigned RemoteScreen renders with zero overflow on Pixel 9 Pro XL (412x915) and clean separation above floating dock',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(412, 915));
    addTearDown(() => tester.binding.setSurfaceSize(null));

    final ws = _FakeWsClient();
    await tester.pumpWidget(
      MaterialApp(
        theme: ThemeData.dark(useMaterial3: true),
        home: Scaffold(
          body: SafeArea(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(20, 12, 20, 16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const SizedBox(height: 52), // Host header
                  const SizedBox(height: 14),
                  const SizedBox(height: 52), // PC | TV switch row
                  const SizedBox(height: 14),
                  Expanded(
                    child: RemoteScreen(
                      deviceId: 'phone-test',
                      wsClient: ws,
                      target: 'tv',
                      tvMedia: const {
                        'target': 'tv',
                        'player': 'YouTube',
                        'status': 'playing',
                        'title': 'Calm Material 3 Expressive Video Title',
                        'artist': 'Ecosystem Studio',
                        'volume': 0.42,
                        'position_ms': 45000,
                        'duration_ms': 240000,
                        'can_seek': true,
                      },
                    ),
                  ),
                  const SizedBox(height: 16),
                  // Simulated single floating bottom dock pill
                  Center(
                    child: Container(
                      key: const Key('simulated_floating_dock'),
                      height: 72,
                      width: 340,
                      decoration: BoxDecoration(
                        color: Colors.grey.shade900,
                        borderRadius: BorderRadius.circular(40),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(tester.takeException(), isNull);
    final backRect = tester.getRect(find.byKey(const Key('remote_btn_back')));
    final homeRect = tester.getRect(find.byKey(const Key('remote_btn_home')));
    final dockRect =
        tester.getRect(find.byKey(const Key('simulated_floating_dock')));

    // Back and Home sit cleanly above the single floating dock with no collision
    expect(backRect.bottom, lessThan(dockRect.top));
    expect(homeRect.bottom, lessThan(dockRect.top));
    expect((backRect.top - homeRect.top).abs(), lessThan(2.0));
  });
}
