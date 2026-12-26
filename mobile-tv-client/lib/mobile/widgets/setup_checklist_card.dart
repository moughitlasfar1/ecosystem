import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../../core/protocol.dart';
import '../../core/ui_tokens.dart';

/// Returns true when the Phone first-launch checklist should be visible.
/// Optional extras (Notification Access, Wi-Fi Cursor) never block completion.
bool shouldShowPhoneChecklist({
  required bool hasPairedDevice,
  required bool batteryUnrestricted,
  required bool notificationsGranted,
  required bool dismissed,
  bool forceOpen = false,
}) {
  if (forceOpen) return true;
  if (dismissed) return false;
  return !(hasPairedDevice && batteryUnrestricted && notificationsGranted);
}

/// Returns true when the Android Smart TV setup checklist should be visible.
bool shouldShowTvChecklist({
  required bool isPaired,
  required bool notifAccessEnabled,
  required bool accessibilityEnabled,
  required bool dismissed,
  bool forceOpen = false,
}) {
  if (forceOpen) return true;
  if (dismissed) return false;
  return !(isPaired && notifAccessEnabled && accessibilityEnabled);
}

/// Minimal, calm 3-step onboarding card for Android Phone (`mobile_home.dart`).
/// Reuses borderless tonal surfaces, green/amber status dots, and <= 200ms ease-out motion.
class PhoneSetupChecklistCard extends StatelessWidget {
  final bool hasPairedDevice;
  final List<DiscoveredPeer> discoveredPeers;
  final bool batteryUnrestricted;
  final bool notificationsGranted;
  final bool notifAccessEnabled;
  final bool accessibilityEnabled;
  final bool isModal;

  final VoidCallback onPairManual;
  final ValueChanged<DiscoveredPeer> onPairPeer;
  final VoidCallback onRequestBatteryUnrestricted;
  final VoidCallback onRequestNotifications;
  final VoidCallback onOpenNotificationAccess;
  final VoidCallback onOpenAccessibility;
  final VoidCallback onDismiss;

  const PhoneSetupChecklistCard({
    super.key,
    required this.hasPairedDevice,
    this.discoveredPeers = const [],
    required this.batteryUnrestricted,
    required this.notificationsGranted,
    required this.notifAccessEnabled,
    required this.accessibilityEnabled,
    this.isModal = false,
    required this.onPairManual,
    required this.onPairPeer,
    required this.onRequestBatteryUnrestricted,
    required this.onRequestNotifications,
    required this.onOpenNotificationAccess,
    required this.onOpenAccessibility,
    required this.onDismiss,
  });

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final cardBg = cs.brightness == Brightness.dark
        ? cs.surfaceContainerHigh
        : cs.surfaceContainerLow;
    final innerBg = cs.brightness == Brightness.dark
        ? cs.surfaceContainerHighest
        : cs.surfaceContainerLowest;

    final bgReady = batteryUnrestricted && notificationsGranted;
    final doneRequired = (hasPairedDevice ? 1 : 0) + (bgReady ? 1 : 0);
    final allRequiredDone = doneRequired == 2;

    final card = Material(
      key: const Key('phone_setup_checklist_card'),
      color: cardBg,
      borderRadius: BorderRadius.circular(24),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Flexible(
                  child: Text(
                    'Quick Setup',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontSize: 16,
                      fontWeight: FontWeight.w900,
                      letterSpacing: -0.3,
                      color: cs.onSurface,
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 8,
                    vertical: 3,
                  ),
                  decoration: BoxDecoration(
                    color: allRequiredDone
                        ? kStatusConnected.withValues(alpha: 0.16)
                        : cs.primaryContainer,
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text(
                    allRequiredDone ? 'Ready' : '$doneRequired/2 ready',
                    maxLines: 1,
                    softWrap: false,
                    style: TextStyle(
                      fontSize: 10,
                      fontWeight: FontWeight.w800,
                      color: allRequiredDone
                          ? kStatusConnected
                          : cs.onPrimaryContainer,
                    ),
                  ),
                ),
                const Spacer(),
                TextButton(
                  key: const Key('phone_setup_dismiss_btn'),
                  style: TextButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 10),
                  ),
                  onPressed: () {
                    HapticFeedback.selectionClick();
                    onDismiss();
                  },
                  child: Text(allRequiredDone || isModal ? 'Done' : 'Skip'),
                ),
              ],
            ),
            const SizedBox(height: 10),

            // Step 1: Pair with a device
            _PhoneStepTile(
              key: const Key('phone_setup_step_pair'),
              bg: innerBg,
              done: hasPairedDevice,
              title: 'Pair with a device',
              subtitle: hasPairedDevice
                  ? 'Encrypted link configured'
                  : (discoveredPeers.isNotEmpty
                      ? 'Found ${discoveredPeers.length} nearby on Wi-Fi'
                      : 'Link your PC or Smart TV on local Wi-Fi'),
              action: hasPairedDevice
                  ? null
                  : Wrap(
                      spacing: 6,
                      runSpacing: 6,
                      children: [
                        for (final peer in discoveredPeers.take(2))
                          ActionChip(
                            backgroundColor: cs.primaryContainer,
                            side: BorderSide.none,
                            label: Text(
                              peer.name,
                              style: TextStyle(
                                fontSize: 12,
                                fontWeight: FontWeight.w700,
                                color: cs.onPrimaryContainer,
                              ),
                            ),
                            onPressed: () {
                              HapticFeedback.selectionClick();
                              onPairPeer(peer);
                            },
                          ),
                        FilledButton.tonal(
                          key: const Key('phone_setup_pair_btn'),
                          style: FilledButton.styleFrom(
                            elevation: 0,
                            visualDensity: VisualDensity.compact,
                            padding: const EdgeInsets.symmetric(horizontal: 12),
                            shape: const StadiumBorder(),
                          ),
                          onPressed: () {
                            HapticFeedback.selectionClick();
                            onPairManual();
                          },
                          child: const Text('Pair / IP'),
                        ),
                      ],
                    ),
            ),

            const SizedBox(height: 8),

            // Step 2: Keep background sync alive
            _PhoneStepTile(
              key: const Key('phone_setup_step_bg'),
              bg: innerBg,
              done: bgReady,
              title: 'Keep background sync alive',
              subtitle: bgReady
                  ? 'Unrestricted battery & notifications active'
                  : 'Prevents Android from pausing clipboard & transfers',
              action: bgReady
                  ? null
                  : Wrap(
                      spacing: 6,
                      runSpacing: 6,
                      children: [
                        if (!batteryUnrestricted)
                          FilledButton.tonal(
                            key: const Key('phone_setup_battery_btn'),
                            style: FilledButton.styleFrom(
                              elevation: 0,
                              visualDensity: VisualDensity.compact,
                              padding:
                                  const EdgeInsets.symmetric(horizontal: 12),
                              shape: const StadiumBorder(),
                            ),
                            onPressed: () {
                              HapticFeedback.selectionClick();
                              onRequestBatteryUnrestricted();
                            },
                            child: const Text('Battery Unrestricted'),
                          ),
                        if (!notificationsGranted)
                          FilledButton.tonal(
                            key: const Key('phone_setup_notif_btn'),
                            style: FilledButton.styleFrom(
                              elevation: 0,
                              visualDensity: VisualDensity.compact,
                              padding:
                                  const EdgeInsets.symmetric(horizontal: 12),
                              shape: const StadiumBorder(),
                            ),
                            onPressed: () {
                              HapticFeedback.selectionClick();
                              onRequestNotifications();
                            },
                            child: const Text('Allow Notifications'),
                          ),
                      ],
                    ),
            ),

            const SizedBox(height: 8),

            // Step 3: Optional extras (never block completion)
            _PhoneStepTile(
              key: const Key('phone_setup_step_optional'),
              bg: innerBg,
              done: notifAccessEnabled && accessibilityEnabled,
              optional: true,
              title: 'Optional extras',
              subtitle: 'Media/notification sync & opt-in Wi-Fi Cursor',
              action: Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  ActionChip(
                    key: const Key('phone_setup_notif_access_btn'),
                    backgroundColor: notifAccessEnabled
                        ? kStatusConnected.withValues(alpha: 0.16)
                        : cs.surfaceContainerHighest,
                    side: BorderSide.none,
                    avatar: Icon(
                      notifAccessEnabled
                          ? Icons.check_circle_rounded
                          : Icons.notifications_active_outlined,
                      size: 16,
                      color: notifAccessEnabled
                          ? kStatusConnected
                          : cs.onSurfaceVariant,
                    ),
                    label: Text(
                      notifAccessEnabled
                          ? 'Notification Access On'
                          : 'Notification Access',
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w700,
                        color: cs.onSurface,
                      ),
                    ),
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      onOpenNotificationAccess();
                    },
                  ),
                  ActionChip(
                    key: const Key('phone_setup_accessibility_btn'),
                    backgroundColor: accessibilityEnabled
                        ? kStatusConnected.withValues(alpha: 0.16)
                        : cs.surfaceContainerHighest,
                    side: BorderSide.none,
                    avatar: Icon(
                      accessibilityEnabled
                          ? Icons.check_circle_rounded
                          : Icons.mouse_outlined,
                      size: 16,
                      color: accessibilityEnabled
                          ? kStatusConnected
                          : cs.onSurfaceVariant,
                    ),
                    label: Text(
                      accessibilityEnabled
                          ? 'Wi-Fi Cursor On'
                          : 'Wi-Fi Cursor',
                      style: TextStyle(
                        fontSize: 11,
                        fontWeight: FontWeight.w700,
                        color: cs.onSurface,
                      ),
                    ),
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      onOpenAccessibility();
                    },
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );

    if (isModal) return card;

    return TweenAnimationBuilder<double>(
      tween: Tween(begin: 0.0, end: 1.0),
      duration: const Duration(milliseconds: 180),
      curve: kEaseOut,
      builder: (context, t, child) => Opacity(
        opacity: t,
        child: Transform.scale(
          scale: 0.96 + 0.04 * t,
          child: child,
        ),
      ),
      child: card,
    );
  }
}

class _PhoneStepTile extends StatelessWidget {
  final Color bg;
  final bool done;
  final bool optional;
  final String title;
  final String subtitle;
  final Widget? action;

  const _PhoneStepTile({
    super.key,
    required this.bg,
    required this.done,
    this.optional = false,
    required this.title,
    required this.subtitle,
    this.action,
  });

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(18),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              EcosystemStatusDot(connected: done || optional, size: 8),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: 13,
                    fontWeight: FontWeight.w800,
                    color: cs.onSurface,
                  ),
                ),
              ),
              if (optional)
                Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 7,
                    vertical: 2,
                  ),
                  decoration: BoxDecoration(
                    color: cs.surfaceContainerHighest,
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text(
                    'Optional',
                    style: TextStyle(
                      fontSize: 10,
                      fontWeight: FontWeight.w700,
                      color: cs.onSurfaceVariant,
                    ),
                  ),
                ),
            ],
          ),
          const SizedBox(height: 3),
          Padding(
            padding: const EdgeInsets.only(left: 16),
            child: Text(
              subtitle,
              style: TextStyle(
                fontSize: 11,
                fontWeight: FontWeight.w600,
                color: cs.onSurfaceVariant,
              ),
            ),
          ),
          if (action != null) ...[
            const SizedBox(height: 8),
            Padding(
              padding: const EdgeInsets.only(left: 16),
              child: action!,
            ),
          ],
        ],
      ),
    );
  }
}

/// 10-foot D-pad focusable onboarding checklist overlay for Android Smart TV.
/// Uses Duration.zero high-contrast focus borders (instant D-pad response).
class TvSetupChecklistOverlay extends StatelessWidget {
  final bool isPaired;
  final bool? isPcPaired;
  final bool notifAccessEnabled;
  final bool accessibilityEnabled;
  final String pinDisplay;
  final String fingerprint;
  final int pairingRemainingSecs;
  final bool pairingOpen;
  final VoidCallback onPairByIpPin;
  final VoidCallback onOpenNotificationSettings;
  final VoidCallback onOpenAccessibilitySettings;
  final VoidCallback onDismiss;

  const TvSetupChecklistOverlay({
    super.key,
    required this.isPaired,
    this.isPcPaired,
    required this.notifAccessEnabled,
    required this.accessibilityEnabled,
    required this.pinDisplay,
    required this.fingerprint,
    required this.pairingRemainingSecs,
    required this.pairingOpen,
    required this.onPairByIpPin,
    required this.onOpenNotificationSettings,
    required this.onOpenAccessibilitySettings,
    required this.onDismiss,
  });

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final pcLinked = isPcPaired ?? isPaired;
    final doneCount = (pcLinked ? 1 : 0) +
        (notifAccessEnabled ? 1 : 0) +
        (accessibilityEnabled ? 1 : 0);

    return ColoredBox(
      color: cs.surface.withValues(alpha: 0.92),
      child: Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.symmetric(vertical: 24, horizontal: 32),
          child: Container(
            key: const Key('tv_setup_checklist_overlay'),
            width: 780,
            padding: const EdgeInsets.all(28),
            decoration: BoxDecoration(
              color: cs.surfaceContainerHigh,
              borderRadius: BorderRadius.circular(32),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    Flexible(
                      child: Text(
                        'Pair this TV',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 26,
                          fontWeight: FontWeight.w900,
                          color: cs.onSurface,
                        ),
                      ),
                    ),
                    const SizedBox(width: 12),
                    Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 12,
                        vertical: 4,
                      ),
                      decoration: BoxDecoration(
                        color: cs.primaryContainer,
                        borderRadius: BorderRadius.circular(999),
                      ),
                      child: Text(
                        '$doneCount/3 ready',
                        maxLines: 1,
                        softWrap: false,
                        style: TextStyle(
                          fontSize: 13,
                          fontWeight: FontWeight.w800,
                          color: cs.onPrimaryContainer,
                        ),
                      ),
                    ),
                    const Spacer(),
                    _TvFocusButton(
                      key: const Key('tv_setup_dismiss_btn'),
                      label: doneCount == 3 ? 'Done' : 'Skip / Done',
                      onPressed: onDismiss,
                    ),
                  ],
                ),
                const SizedBox(height: 18),

                // Step 1: Pair with PC or Phone
                _TvStepCard(
                  key: const Key('tv_setup_step_pair'),
                  done: pcLinked,
                  title: '1. Pair with PC or Phone',
                  subtitle: pcLinked
                      ? 'Paired and encrypted on local Wi-Fi'
                      : (isPaired
                          ? 'Phone connected · Pair with your PC Hub to cast from Desktop'
                          : 'Enter this PIN on your PC Hub or Phone${pairingOpen && pairingRemainingSecs > 0 ? ' (${pairingRemainingSecs}s)' : ''}'),
                  extra: pcLinked
                      ? null
                      : Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              pinDisplay,
                              style: TextStyle(
                                fontSize: 36,
                                fontWeight: FontWeight.w900,
                                letterSpacing: 5,
                                fontFeatures: const [
                                  FontFeature.tabularFigures()
                                ],
                                color: cs.primary,
                              ),
                            ),
                            if (fingerprint.isNotEmpty)
                              Text(
                                'SHA-256 ${middleTruncate(fingerprint, maxChars: 18)}',
                                style: TextStyle(
                                  fontFamily: 'monospace',
                                  fontSize: 13,
                                  color: cs.onSurfaceVariant,
                                ),
                              ),
                          ],
                        ),
                  trailing: pcLinked
                      ? null
                      : _TvFocusButton(
                          label: 'Pair PC by IP/PIN',
                          primary: true,
                          onPressed: onPairByIpPin,
                        ),
                ),

                const SizedBox(height: 12),

                // Step 2: Media & Seek Access (NotificationListenerService)
                _TvStepCard(
                  key: const Key('tv_setup_step_media'),
                  done: notifAccessEnabled,
                  title: '2. Media & Seek Access',
                  subtitle: notifAccessEnabled
                      ? 'NotificationListenerService enabled — exact YouTube duration & native seek active'
                      : 'Enable NotificationListenerService for exact YouTube duration/seek (tap-skip works as fallback)',
                  trailing: notifAccessEnabled
                      ? null
                      : _TvFocusButton(
                          key: const Key('tv_setup_media_btn'),
                          label: 'Open Settings',
                          onPressed: onOpenNotificationSettings,
                        ),
                ),

                const SizedBox(height: 12),

                // Step 3: Global Remote Control (Accessibility Service)
                _TvStepCard(
                  key: const Key('tv_setup_step_remote'),
                  done: accessibilityEnabled,
                  title: '3. Global Remote Control',
                  subtitle: accessibilityEnabled
                      ? 'Accessibility Service enabled — D-pad/Back/Home works across apps'
                      : 'Enable Accessibility Service for D-pad/Back/Home across all TV apps',
                  trailing: accessibilityEnabled
                      ? null
                      : _TvFocusButton(
                          key: const Key('tv_setup_remote_btn'),
                          label: 'Open Settings',
                          onPressed: onOpenAccessibilitySettings,
                        ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _TvStepCard extends StatelessWidget {
  final bool done;
  final String title;
  final String subtitle;
  final Widget? extra;
  final Widget? trailing;

  const _TvStepCard({
    super.key,
    required this.done,
    required this.title,
    required this.subtitle,
    this.extra,
    this.trailing,
  });

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 16),
      decoration: BoxDecoration(
        color: cs.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(22),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: [
          EcosystemStatusDot(connected: done, size: 12),
          const SizedBox(width: 16),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  style: TextStyle(
                    fontSize: 18,
                    fontWeight: FontWeight.w800,
                    color: cs.onSurface,
                  ),
                ),
                const SizedBox(height: 4),
                Text(
                  subtitle,
                  style: TextStyle(
                    fontSize: 13,
                    fontWeight: FontWeight.w600,
                    color: cs.onSurfaceVariant,
                  ),
                ),
                if (extra != null) ...[
                  const SizedBox(height: 8),
                  extra!,
                ],
              ],
            ),
          ),
          if (trailing != null) ...[
            const SizedBox(width: 16),
            trailing!,
          ],
        ],
      ),
    );
  }
}

class _TvFocusButton extends StatefulWidget {
  final String label;
  final bool primary;
  final VoidCallback onPressed;

  const _TvFocusButton({
    super.key,
    required this.label,
    this.primary = false,
    required this.onPressed,
  });

  @override
  State<_TvFocusButton> createState() => _TvFocusButtonState();
}

class _TvFocusButtonState extends State<_TvFocusButton> {
  bool _focused = false;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final bg = widget.primary ? cs.primary : cs.surfaceContainerHigh;
    final fg = widget.primary ? cs.onPrimary : cs.onSurface;
    return Focus(
      onFocusChange: (f) => setState(() => _focused = f),
      onKeyEvent: (_, event) {
        if (event is KeyDownEvent &&
            (event.logicalKey == LogicalKeyboardKey.select ||
                event.logicalKey == LogicalKeyboardKey.enter)) {
          widget.onPressed();
          return KeyEventResult.handled;
        }
        return KeyEventResult.ignored;
      },
      child: GestureDetector(
        onTap: widget.onPressed,
        // Zero animation on D-pad focus switch (Duration.zero)
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 11),
          decoration: BoxDecoration(
            color: bg,
            borderRadius: BorderRadius.circular(999),
            border: Border.all(
              color: _focused ? cs.onSurface : Colors.transparent,
              width: _focused ? 3 : 0,
            ),
          ),
          child: Text(
            widget.label,
            maxLines: 1,
            style: TextStyle(
              fontSize: 14,
              fontWeight: FontWeight.w800,
              color: fg,
            ),
          ),
        ),
      ),
    );
  }
}
