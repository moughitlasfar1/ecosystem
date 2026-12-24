import 'dart:async';
import 'package:dynamic_color/dynamic_color.dart';
import 'package:flutter/material.dart';
import 'package:shared_preferences/shared_preferences.dart';

extension EcosystemSurfaceTokens on ColorScheme {
  Color get cardSurface =>
      brightness == Brightness.dark ? surfaceContainerHigh : surfaceContainerLowest;

  Color get elevatedControl =>
      brightness == Brightness.dark ? surfaceContainerHighest : surfaceContainerLowest;

  Color get dockSurface =>
      brightness == Brightness.dark ? surfaceContainerHighest : surfaceContainerHigh;

  Color get mediaCardSurface =>
      brightness == Brightness.dark ? surfaceContainerHigh : surfaceContainerLowest;

  Color get cardBorder =>
      outlineVariant.withValues(alpha: brightness == Brightness.dark ? 0.55 : 0.45);
}

class EcosystemColorPreset {
  final String id;
  final String name;
  final Color seedColor;
  final Color darkSurfacePreview;
  final Color lightSurfacePreview;

  const EcosystemColorPreset({
    required this.id,
    required this.name,
    required this.seedColor,
    required this.darkSurfacePreview,
    required this.lightSurfacePreview,
  });

  int get seedArgb => seedColor.toARGB32();
}

/// 10 Curated Material 3 Expressive Palettes synchronized across Phone, TV, and PC Hub.
const List<EcosystemColorPreset> kEcosystemColorPresets = [
  EcosystemColorPreset(
    id: 'midnight_emerald',
    name: 'Midnight Emerald',
    seedColor: Color(0xFF174D38),
    darkSurfacePreview: Color(0xFF071D16),
    lightSurfacePreview: Color(0xFFD6F7E8),
  ),
  EcosystemColorPreset(
    id: 'sunset_coral',
    name: 'Sunset Coral',
    seedColor: Color(0xFFE25454),
    darkSurfacePreview: Color(0xFF351016),
    lightSurfacePreview: Color(0xFFFFE5DE),
  ),
  EcosystemColorPreset(
    id: 'arctic_ice',
    name: 'Arctic Ice',
    seedColor: Color(0xFF1E7EA0),
    darkSurfacePreview: Color(0xFF0B2A3D),
    lightSurfacePreview: Color(0xFFE6F8FF),
  ),
  EcosystemColorPreset(
    id: 'royal_sapphire',
    name: 'Royal Sapphire',
    seedColor: Color(0xFF3B82F6),
    darkSurfacePreview: Color(0xFF091747),
    lightSurfacePreview: Color(0xFFE6F0FF),
  ),
  EcosystemColorPreset(
    id: 'champagne_gold',
    name: 'Champagne Gold',
    seedColor: Color(0xFFD1A450),
    darkSurfacePreview: Color(0xFF2E1A05),
    lightSurfacePreview: Color(0xFFFFF5E1),
  ),
  EcosystemColorPreset(
    id: 'dusty_rose',
    name: 'Dusty Rose',
    seedColor: Color(0xFF98546D),
    darkSurfacePreview: Color(0xFF381A27),
    lightSurfacePreview: Color(0xFFF7E4E9),
  ),
  EcosystemColorPreset(
    id: 'cyber_lime',
    name: 'Cyber Lime',
    seedColor: Color(0xFF8FD728),
    darkSurfacePreview: Color(0xFF0B1405),
    lightSurfacePreview: Color(0xFFEAFED6),
  ),
  EcosystemColorPreset(
    id: 'teal_ocean',
    name: 'Teal Ocean',
    seedColor: Color(0xFF0FA3A8),
    darkSurfacePreview: Color(0xFF062C30),
    lightSurfacePreview: Color(0xFFD9FAF6),
  ),
  EcosystemColorPreset(
    id: 'amethyst',
    name: 'Amethyst',
    seedColor: Color(0xFF7038A5),
    darkSurfacePreview: Color(0xFF24103D),
    lightSurfacePreview: Color(0xFFF3E8FF),
  ),
  EcosystemColorPreset(
    id: 'burnt_copper',
    name: 'Burnt Copper',
    seedColor: Color(0xFFD2693C),
    darkSurfacePreview: Color(0xFF3B1F0E),
    lightSurfacePreview: Color(0xFFFCE9D8),
  ),
];

/// Material 3 Expressive theme state + persistence + cross-device `theme_sync` controller.
class ThemeManager extends ChangeNotifier {
  static const _prefModeKey = 'ecosystem_theme_mode_v1';
  static const _prefDynamicKey = 'ecosystem_theme_dynamic_v1';
  static const _prefSeedKey = 'ecosystem_theme_seed_v1';
  static const _prefPresetKey = 'ecosystem_theme_preset_v1';
  static const _prefSyncEnabledKey = 'ecosystem_theme_sync_enabled_v1';

  ThemeMode _themeMode = ThemeMode.system;
  bool _useDynamicColor = true;
  bool _themeSyncEnabled = true;
  int _seedValue = 0xFFD2693C; // Burnt Copper fallback when wallpaper dynamic color is off
  int? _capturedDynamicSeed;
  String _presetId = 'burnt_copper';
  bool _loaded = false;

  final StreamController<Map<String, dynamic>> _localChangesController =
      StreamController<Map<String, dynamic>>.broadcast();

  ThemeMode get themeMode => _themeMode;
  bool get useDynamicColor => _useDynamicColor;
  bool get themeSyncEnabled => _themeSyncEnabled;
  int get seedValue => _seedValue;
  int? get capturedDynamicSeed => _capturedDynamicSeed;
  int get effectiveSyncSeed =>
      (_useDynamicColor && _capturedDynamicSeed != null)
          ? _capturedDynamicSeed!
          : _seedValue;
  String get presetId => _presetId;
  bool get isLoaded => _loaded;
  Color get seedColor => Color(effectiveSyncSeed);
  Stream<Map<String, dynamic>> get localChanges =>
      _localChangesController.stream;

  void captureDynamicSeed(Color? primaryColor, {bool emitIfChanged = false}) {
    if (primaryColor == null) return;
    final normalized = (primaryColor.toARGB32() | 0xFF000000) & 0xFFFFFFFF;
    if (_capturedDynamicSeed == normalized) return;
    _capturedDynamicSeed = normalized;
    notifyListeners();
    if (emitIfChanged && _useDynamicColor) {
      _emitLocalChange();
    }
  }

  EcosystemColorPreset? get activePreset {
    for (final p in kEcosystemColorPresets) {
      if (p.id == _presetId || p.seedArgb == _seedValue) {
        return p;
      }
    }
    return null;
  }

  static String modeToWire(ThemeMode mode) {
    switch (mode) {
      case ThemeMode.light:
        return 'light';
      case ThemeMode.dark:
        return 'dark';
      case ThemeMode.system:
        return 'system';
    }
  }

  static ThemeMode wireToMode(String? raw) {
    switch (raw?.toLowerCase()) {
      case 'light':
        return ThemeMode.light;
      case 'dark':
        return ThemeMode.dark;
      default:
        return ThemeMode.system;
    }
  }

  static String? matchPresetIdForSeed(int argb) {
    for (final preset in kEcosystemColorPresets) {
      if (preset.seedArgb == argb) return preset.id;
    }
    return null;
  }

  Future<void> load() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      final rawMode = prefs.getString(_prefModeKey);
      final rawDynamic = prefs.getBool(_prefDynamicKey);
      final rawSeed = prefs.getInt(_prefSeedKey);
      final rawPreset = prefs.getString(_prefPresetKey);
      final rawSyncEnabled = prefs.getBool(_prefSyncEnabledKey);

      if (rawMode != null) _themeMode = wireToMode(rawMode);
      if (rawDynamic != null) _useDynamicColor = rawDynamic;
      if (rawSyncEnabled != null) _themeSyncEnabled = rawSyncEnabled;
      if (rawSeed != null) _seedValue = rawSeed & 0xFFFFFFFF;
      if (rawPreset != null && rawPreset.isNotEmpty) {
        _presetId = rawPreset;
      } else {
        _presetId = matchPresetIdForSeed(_seedValue) ?? 'custom';
      }
    } catch (_) {}
    _loaded = true;
    notifyListeners();
  }

  Future<void> _persist() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(_prefModeKey, modeToWire(_themeMode));
      await prefs.setBool(_prefDynamicKey, _useDynamicColor);
      await prefs.setBool(_prefSyncEnabledKey, _themeSyncEnabled);
      await prefs.setInt(_prefSeedKey, _seedValue);
      await prefs.setString(_prefPresetKey, _presetId);
    } catch (_) {}
  }

  Map<String, dynamic> toSyncPayload() => {
        'seed': effectiveSyncSeed & 0xFFFFFFFF,
        'mode': modeToWire(_themeMode),
        'use_dynamic_color': _useDynamicColor,
        'preset_id': _useDynamicColor && _capturedDynamicSeed != null
            ? 'wallpaper_dynamic'
            : _presetId,
      };

  void _emitLocalChange() {
    if (!_themeSyncEnabled) return;
    if (!_localChangesController.isClosed) {
      _localChangesController.add(toSyncPayload());
    }
  }

  Future<void> setThemeSyncEnabled(bool enabled) async {
    if (_themeSyncEnabled == enabled) return;
    _themeSyncEnabled = enabled;
    notifyListeners();
    await _persist();
    if (enabled) {
      _emitLocalChange();
    }
  }

  Future<void> setThemeMode(ThemeMode mode) async {
    if (_themeMode == mode) return;
    _themeMode = mode;
    notifyListeners();
    await _persist();
    _emitLocalChange();
  }

  Future<void> setUseDynamicColor(bool enabled) async {
    if (_useDynamicColor == enabled) return;
    _useDynamicColor = enabled;
    notifyListeners();
    await _persist();
    _emitLocalChange();
  }

  Future<void> selectPreset(EcosystemColorPreset preset) async {
    _useDynamicColor = false;
    _seedValue = preset.seedArgb;
    _presetId = preset.id;
    notifyListeners();
    await _persist();
    _emitLocalChange();
  }

  Future<void> setCustomSeed(int argb, {bool disableDynamic = true}) async {
    final normalized = argb & 0xFFFFFFFF;
    if (disableDynamic) _useDynamicColor = false;
    _seedValue = normalized;
    _presetId = matchPresetIdForSeed(normalized) ?? 'custom';
    notifyListeners();
    await _persist();
    _emitLocalChange();
  }

  /// Applies remote `theme_sync` without emitting onto `localChanges` (no echo loop).
  Future<void> applyRemoteThemeSync({
    required int seed,
    required String mode,
    bool? useDynamicColor,
    String? presetId,
  }) async {
    if (!_themeSyncEnabled) return;
    final normalizedSeed = (seed | 0xFF000000) & 0xFFFFFFFF;
    _themeMode = wireToMode(mode);
    _seedValue = normalizedSeed;
    if (useDynamicColor != null) {
      _useDynamicColor = useDynamicColor;
    } else if (presetId != null && presetId != 'custom') {
      _useDynamicColor = false;
    }
    _presetId = (presetId != null && presetId.isNotEmpty)
        ? presetId
        : (matchPresetIdForSeed(normalizedSeed) ?? 'custom');
    notifyListeners();
    await _persist();
  }

  ColorScheme buildColorScheme({
    required Brightness brightness,
    ColorScheme? dynamicScheme,
    bool isTv = false,
  }) {
    if (!isTv && _useDynamicColor && dynamicScheme != null) {
      return dynamicScheme.harmonized();
    }
    final Color effectiveSeed;
    if (isTv) {
      effectiveSeed = _seedValue != 0xFFD2693C
          ? Color(_seedValue)
          : const Color(0xFF0FA3A8); // Teal Ocean default for TV when no preset chosen
    } else {
      effectiveSeed = Color(_seedValue);
    }

    return ColorScheme.fromSeed(
      seedColor: effectiveSeed,
      brightness: brightness,
      dynamicSchemeVariant: DynamicSchemeVariant.tonalSpot,
    );
  }

  ThemeData buildThemeData({
    required Brightness brightness,
    ColorScheme? dynamicScheme,
    bool isTv = false,
  }) {
    final scheme = buildColorScheme(
      brightness: brightness,
      dynamicScheme: dynamicScheme,
      isTv: isTv,
    );

    return ThemeData(
      useMaterial3: true,
      brightness: brightness,
      colorScheme: scheme,
      scaffoldBackgroundColor: scheme.surface,
      splashFactory: InkSparkle.splashFactory,
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          shape: const StadiumBorder(),
          padding: EdgeInsets.symmetric(
            horizontal: isTv ? 24 : 20,
            vertical: 14,
          ),
          textStyle: TextStyle(
            fontWeight: FontWeight.w800,
            fontSize: isTv ? 16 : 15,
            letterSpacing: -0.2,
          ),
        ),
      ),
      cardTheme: CardThemeData(
        color: scheme.cardSurface,
        elevation: 0,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(isTv ? 36 : 32),
          side: BorderSide(color: scheme.cardBorder, width: 1),
        ),
      ),
      dialogTheme: DialogThemeData(
        backgroundColor: scheme.surfaceContainerLow,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(isTv ? 36 : 32),
        ),
        titleTextStyle: TextStyle(
          color: scheme.onSurface,
          fontSize: isTv ? 26 : 22,
          fontWeight: FontWeight.w900,
          letterSpacing: -0.5,
        ),
      ),
      bottomSheetTheme: BottomSheetThemeData(
        backgroundColor: scheme.surfaceContainerLow,
        shape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(top: Radius.circular(36)),
        ),
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: scheme.cardSurface,
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(22),
          borderSide: BorderSide.none,
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(22),
          borderSide: BorderSide(color: scheme.outlineVariant, width: 1),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(22),
          borderSide: BorderSide(color: scheme.primary, width: 2),
        ),
        contentPadding:
            const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
      ),
      snackBarTheme: SnackBarThemeData(
        backgroundColor: scheme.inverseSurface,
        contentTextStyle: TextStyle(
          color: scheme.onInverseSurface,
          fontWeight: FontWeight.w700,
        ),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        behavior: SnackBarBehavior.floating,
      ),
    );
  }

  @override
  void dispose() {
    _localChangesController.close();
    super.dispose();
  }
}
