import 'package:flutter_test/flutter_test.dart';
import 'package:ecosystem_mobile_tv_client/core/connection_grace.dart';
import 'package:ecosystem_mobile_tv_client/core/handoff_url.dart';
import 'package:ecosystem_mobile_tv_client/core/protocol.dart';

void main() {
  test('extractHandoffTimestampMs parses query and fragment timestamps', () {
    expect(
      extractHandoffTimestampMs('https://www.youtube.com/watch?v=abc&t=125'),
      125000,
    );
    expect(
      extractHandoffTimestampMs('https://youtu.be/abc?t=1m30s'),
      90000,
    );
    expect(
      extractHandoffTimestampMs('https://vimeo.com/12345#t=45s'),
      45000,
    );
    expect(
      extractHandoffTimestampMs('https://www.twitch.tv/videos/987?t=1h1m5s'),
      3665000,
    );
    expect(
      extractHandoffTimestampMs('https://example.com/page'),
      isNull,
    );
  });

  test('applyHandoffTimestamp rewrites supported media URLs safely', () {
    expect(
      applyHandoffTimestamp(
        'https://www.youtube.com/watch?v=abc123&t=10',
        125000,
      ),
      'https://www.youtube.com/watch?v=abc123&t=125',
    );
    expect(
      applyHandoffTimestamp('https://youtu.be/abc123', 62500),
      'https://youtu.be/abc123?t=62',
    );
    expect(
      applyHandoffTimestamp('https://vimeo.com/123456', 45000),
      'https://vimeo.com/123456#t=45s',
    );
    expect(
      applyHandoffTimestamp('https://www.twitch.tv/videos/98765', 3665000),
      'https://www.twitch.tv/videos/98765?t=1h1m5s',
    );
    expect(
      applyHandoffTimestamp('https://example.com/article', 90000),
      'https://example.com/article',
    );
    expect(
      applyHandoffTimestamp('javascript:alert(1)', 90000),
      'javascript:alert(1)',
    );
    expect(formatHandoffTimestamp(125000), '2:05');
    expect(formatHandoffTimestamp(3665000), '1:01:05');
  });

  test('EcosystemMessage.handoffActivity encodes position_ms and target', () {
    final msg = EcosystemMessage.handoffActivity(
      deviceId: 'phone-1',
      activityType: 'url',
      url: 'https://youtu.be/abc?t=125',
      title: 'Demo',
      autoOpen: true,
      positionMs: 125000,
      target: 'tv',
    );
    expect(msg.type, 'handoff_activity');
    expect(msg.fields['position_ms'], 125000);
    expect(msg.fields['target'], 'tv');
    expect(msg.fields['auto_open'], isTrue);
  });

  test('ConnectionGraceTracker holds connected for 3s grace period and cancels on recovery', () async {
    final states = <bool>[];
    final tracker = ConnectionGraceTracker(
      gracePeriod: const Duration(milliseconds: 60),
      onChanged: states.add,
    );
    addTearDown(tracker.dispose);

    tracker.update(true);
    expect(tracker.displayConnected, isTrue);

    // Brief drop recovers inside grace period -> stays connected without flicker
    tracker.update(false);
    expect(tracker.displayConnected, isTrue);
    await Future<void>.delayed(const Duration(milliseconds: 25));
    tracker.update(true);
    await Future<void>.delayed(const Duration(milliseconds: 60));
    expect(tracker.displayConnected, isTrue);
    expect(states, [true]);

    // Sustained drop flips after grace expires
    tracker.update(false);
    expect(tracker.displayConnected, isTrue);
    await Future<void>.delayed(const Duration(milliseconds: 85));
    expect(tracker.displayConnected, isFalse);
    expect(states, [true, false]);
  });

  test('chooseSmartInitialTarget prioritizes playing TV, then PC, then connected TV', () {
    expect(
      chooseSmartInitialTarget(
        tvPlaying: true,
        pcPlaying: true,
        pcConnected: true,
        tvConnected: true,
      ),
      'tv',
    );
    expect(
      chooseSmartInitialTarget(
        tvPlaying: false,
        pcPlaying: true,
        pcConnected: true,
        tvConnected: true,
      ),
      'pc',
    );
    expect(
      chooseSmartInitialTarget(
        tvPlaying: false,
        pcPlaying: false,
        pcConnected: true,
        tvConnected: true,
      ),
      'pc',
    );
    expect(
      chooseSmartInitialTarget(
        tvPlaying: false,
        pcPlaying: false,
        pcConnected: false,
        tvConnected: true,
      ),
      'tv',
    );
  });
}
