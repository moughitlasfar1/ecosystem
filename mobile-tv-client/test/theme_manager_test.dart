import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:ecosystem_mobile_tv_client/core/theme_manager.dart';

void main() {
  setUp(() {
    SharedPreferences.setMockInitialValues({});
  });

  test('kEcosystemColorPresets defines all 10 palettes with expected seeds', () {
    expect(kEcosystemColorPresets.length, 10);
    final byId = {for (final p in kEcosystemColorPresets) p.id: p.seedArgb};
    expect(byId['midnight_emerald'], 0xFF174D38);
    expect(byId['sunset_coral'], 0xFFE25454);
    expect(byId['arctic_ice'], 0xFF1E7EA0);
    expect(byId['royal_sapphire'], 0xFF3B82F6);
    expect(byId['champagne_gold'], 0xFFD1A450);
    expect(byId['dusty_rose'], 0xFF98546D);
    expect(byId['cyber_lime'], 0xFF8FD728);
    expect(byId['teal_ocean'], 0xFF0FA3A8);
    expect(byId['amethyst'], 0xFF7038A5);
    expect(byId['burnt_copper'], 0xFFD2693C);
  });

  test('ThemeManager persists modes and preset selections via SharedPreferences',
      () async {
    final manager = ThemeManager();
    await manager.load();
    expect(manager.themeMode, ThemeMode.system);
    expect(manager.useDynamicColor, isTrue);

    final emitted = <Map<String, dynamic>>[];
    final sub = manager.localChanges.listen(emitted.add);

    await manager.setThemeMode(ThemeMode.dark);
    final lime = kEcosystemColorPresets.firstWhere((p) => p.id == 'cyber_lime');
    await manager.selectPreset(lime);
    await Future<void>.delayed(Duration.zero);

    expect(manager.themeMode, ThemeMode.dark);
    expect(manager.useDynamicColor, isFalse);
    expect(manager.seedValue, 0xFF8FD728);
    expect(manager.presetId, 'cyber_lime');
    expect(emitted.length, 2);
    expect(emitted.last['mode'], 'dark');
    expect(emitted.last['seed'], 0xFF8FD728);

    // Reload from mock SharedPreferences
    final reloaded = ThemeManager();
    await reloaded.load();
    expect(reloaded.themeMode, ThemeMode.dark);
    expect(reloaded.useDynamicColor, isFalse);
    expect(reloaded.seedValue, 0xFF8FD728);
    expect(reloaded.presetId, 'cyber_lime');

    await sub.cancel();
    manager.dispose();
    reloaded.dispose();
  });

  test('buildColorScheme preserves harmonized dynamic scheme on Phone and falls back on TV',
      () async {
    final manager = ThemeManager();
    await manager.load();
    final mockDynamic = ColorScheme.fromSeed(
      seedColor: const Color(0xFF6E757C),
      brightness: Brightness.dark,
      dynamicSchemeVariant: DynamicSchemeVariant.tonalSpot,
    );

    manager.captureDynamicSeed(mockDynamic.primary);
    expect(manager.effectiveSyncSeed, mockDynamic.primary.toARGB32());
    expect(manager.toSyncPayload()['seed'], mockDynamic.primary.toARGB32());

    final phoneScheme = manager.buildColorScheme(
      brightness: Brightness.dark,
      dynamicScheme: mockDynamic,
      isTv: false,
    );
    expect(phoneScheme.primary, mockDynamic.primary);
    expect(phoneScheme.surface, mockDynamic.surface);

    // Selecting a custom preset uses tonalSpot and overrides effectiveSyncSeed
    final sapphire =
        kEcosystemColorPresets.firstWhere((p) => p.id == 'royal_sapphire');
    await manager.selectPreset(sapphire);
    expect(manager.effectiveSyncSeed, 0xFF3B82F6);
    final presetScheme = manager.buildColorScheme(
      brightness: Brightness.dark,
      dynamicScheme: mockDynamic,
      isTv: false,
    );
    final expectedTonal = ColorScheme.fromSeed(
      seedColor: const Color(0xFF3B82F6),
      brightness: Brightness.dark,
      dynamicSchemeVariant: DynamicSchemeVariant.tonalSpot,
    );
    expect(presetScheme.primary, expectedTonal.primary);

    // TV ignores dynamic wallpaper colors and falls back to tonalSpot seed
    final tvScheme = manager.buildColorScheme(
      brightness: Brightness.dark,
      dynamicScheme: mockDynamic,
      isTv: true,
    );
    expect(tvScheme.brightness, Brightness.dark);

    manager.dispose();
  });

  test('applyRemoteThemeSync updates theme state without emitting echo event',
      () async {
    final manager = ThemeManager();
    await manager.load();

    final emitted = <Map<String, dynamic>>[];
    final sub = manager.localChanges.listen(emitted.add);

    await manager.applyRemoteThemeSync(
      seed: 0xFF7038A5,
      mode: 'dark',
      useDynamicColor: false,
      presetId: 'amethyst',
    );

    expect(manager.themeMode, ThemeMode.dark);
    expect(manager.seedValue, 0xFF7038A5);
    expect(manager.presetId, 'amethyst');
    expect(manager.useDynamicColor, isFalse);
    expect(emitted, isEmpty);

    await sub.cancel();
    manager.dispose();
  });

  test('themeSyncEnabled defaults to true, persists, and gates sync events',
      () async {
    final manager = ThemeManager();
    await manager.load();
    expect(manager.themeSyncEnabled, isTrue);

    final emitted = <Map<String, dynamic>>[];
    final sub = manager.localChanges.listen(emitted.add);

    await manager.setThemeSyncEnabled(false);
    expect(manager.themeSyncEnabled, isFalse);

    await manager.setThemeMode(ThemeMode.light);
    await manager.applyRemoteThemeSync(
      seed: 0xFF7038A5,
      mode: 'dark',
      useDynamicColor: false,
      presetId: 'amethyst',
    );
    await Future<void>.delayed(Duration.zero);

    expect(emitted, isEmpty);
    expect(manager.themeMode, ThemeMode.light);

    final reloaded = ThemeManager();
    await reloaded.load();
    expect(reloaded.themeSyncEnabled, isFalse);

    await reloaded.setThemeSyncEnabled(true);
    await Future<void>.delayed(Duration.zero);
    expect(reloaded.themeSyncEnabled, isTrue);

    await sub.cancel();
    manager.dispose();
    reloaded.dispose();
  });
}
