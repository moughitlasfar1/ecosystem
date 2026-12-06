import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';
import 'core/clipboard_bridge.dart';
import 'core/l10n.dart';
import 'mobile/mobile_home.dart';
import 'tv/tv_home.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  MediaKit.ensureInitialized();
  SystemChrome.setSystemUIOverlayStyle(
    const SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness: Brightness.dark,
      systemNavigationBarColor: Color(0xFFFFF8F5),
      systemNavigationBarIconBrightness: Brightness.dark,
    ),
  );
  runApp(const EcosystemApp());
}

class EcosystemApp extends StatefulWidget {
  const EcosystemApp({super.key});

  @override
  State<EcosystemApp> createState() => _EcosystemAppState();
}

class _EcosystemAppState extends State<EcosystemApp> {
  final PlatformBridge _platformBridge = PlatformBridge();
  bool _tvMode = false;
  bool _ready = false;
  AppLocale _locale = AppLocale.en;

  @override
  void initState() {
    super.initState();
    _detectFormFactor();
  }

  Future<void> _updateLocale(AppLocale loc) async {
    await EcosystemL10n.saveLocale(loc);
    if (mounted) {
      setState(() => _locale = loc);
    }
  }

  void _applySystemChrome(bool isTv) {
    SystemChrome.setSystemUIOverlayStyle(
      isTv
          ? const SystemUiOverlayStyle(
              statusBarColor: Colors.transparent,
              statusBarIconBrightness: Brightness.light,
              systemNavigationBarColor: Color(0xFF061F21),
              systemNavigationBarIconBrightness: Brightness.light,
            )
          : const SystemUiOverlayStyle(
              statusBarColor: Colors.transparent,
              statusBarIconBrightness: Brightness.dark,
              systemNavigationBarColor: Color(0xFFFFF8F5),
              systemNavigationBarIconBrightness: Brightness.dark,
            ),
    );
  }

  Future<void> _detectFormFactor() async {
    final isTv = await _platformBridge.isAndroidTv();
    final savedLocale = await EcosystemL10n.loadSavedLocale();
    _applySystemChrome(isTv);
    if (mounted) {
      setState(() {
        _tvMode = isTv;
        _locale = savedLocale;
        _ready = true;
      });
    }
  }

  @override
  void dispose() {
    _platformBridge.dispose();
    super.dispose();
  }

  /// Warm Terracotta & Peach Material 3 Expressive theme for Phone.
  ThemeData _buildPhoneExpressiveTheme() {
    final scheme = ColorScheme.fromSeed(
      seedColor: const Color(0xFFA63B1F),
      brightness: Brightness.light,
    ).copyWith(
      primary: const Color(0xFFA63B1F),
      onPrimary: const Color(0xFFFFFFFF),
      primaryContainer: const Color(0xFFFFDBD0),
      onPrimaryContainer: const Color(0xFF3A0B00),
      secondary: const Color(0xFF6B4A3F),
      onSecondary: const Color(0xFFFFFFFF),
      secondaryContainer: const Color(0xFFFFE9E1),
      onSecondaryContainer: const Color(0xFF3A0B00),
      tertiary: const Color(0xFF00696B),
      onTertiary: const Color(0xFFFFFFFF),
      tertiaryContainer: const Color(0xFFBDF0F1),
      onTertiaryContainer: const Color(0xFF002021),
      surface: const Color(0xFFFFF8F5),
      surfaceContainerLowest: const Color(0xFFFFFFFF),
      surfaceContainerLow: const Color(0xFFFFF1EC),
      surfaceContainer: const Color(0xFFFFE9E1),
      surfaceContainerHigh: const Color(0xFFFFDBD0),
      surfaceContainerHighest: const Color(0xFFF6CFC2),
      onSurface: const Color(0xFF3A0B00),
      onSurfaceVariant: const Color(0xFF6B4A3F),
      outline: const Color(0xFFCFA89A),
      outlineVariant: const Color(0xFFE8C9BD),
    );

    return ThemeData(
      useMaterial3: true,
      brightness: Brightness.light,
      colorScheme: scheme,
      scaffoldBackgroundColor: scheme.surface,
      splashFactory: InkSparkle.splashFactory,
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          shape: const StadiumBorder(),
          padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 14),
          textStyle: const TextStyle(
            fontWeight: FontWeight.w800,
            fontSize: 15,
            letterSpacing: -0.2,
          ),
        ),
      ),
      cardTheme: CardThemeData(
        color: scheme.surfaceContainerLowest,
        elevation: 0,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(32)),
      ),
      dialogTheme: DialogThemeData(
        backgroundColor: const Color(0xFFFFF8F5),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(32)),
        titleTextStyle: const TextStyle(
          color: Color(0xFF3A0B00),
          fontSize: 22,
          fontWeight: FontWeight.w900,
          letterSpacing: -0.5,
        ),
      ),
      bottomSheetTheme: const BottomSheetThemeData(
        backgroundColor: Color(0xFFFFF8F5),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(top: Radius.circular(36)),
        ),
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: Colors.white,
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(22),
          borderSide: BorderSide.none,
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(22),
          borderSide: const BorderSide(color: Color(0xFFE8C9BD), width: 1),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(22),
          borderSide: const BorderSide(color: Color(0xFFA63B1F), width: 2),
        ),
        contentPadding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
      ),
      snackBarTheme: SnackBarThemeData(
        backgroundColor: const Color(0xFF2B1710),
        contentTextStyle: const TextStyle(
          color: Color(0xFFFFE9E1),
          fontWeight: FontWeight.w700,
        ),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
        behavior: SnackBarBehavior.floating,
      ),
    );
  }

  /// Deep Abyssal Teal & Aqua 10-foot Material 3 Expressive theme for Android TV.
  ThemeData _buildTvExpressiveTheme() {
    final scheme = ColorScheme.fromSeed(
      seedColor: const Color(0xFF009699),
      brightness: Brightness.dark,
    ).copyWith(
      primary: const Color(0xFF7FD6D8),
      onPrimary: const Color(0xFF002021),
      primaryContainer: const Color(0xFF0F4B4E),
      onPrimaryContainer: const Color(0xFFE6F6F6),
      secondary: const Color(0xFFFFB4A0),
      onSecondary: const Color(0xFF3A0B00),
      secondaryContainer: const Color(0xFFFFDBD0),
      onSecondaryContainer: const Color(0xFF3A0B00),
      surface: const Color(0xFF061F21),
      surfaceContainer: const Color(0xFF0F4B4E),
      surfaceContainerHigh: const Color(0xFF165B5F),
      onSurface: const Color(0xFFE6F6F6),
      onSurfaceVariant: const Color(0xFFA9C9CA),
    );

    return ThemeData(
      useMaterial3: true,
      brightness: Brightness.dark,
      colorScheme: scheme,
      scaffoldBackgroundColor: scheme.surface,
      dialogTheme: DialogThemeData(
        backgroundColor: const Color(0xFF0F4B4E),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(36)),
        titleTextStyle: const TextStyle(
          color: Color(0xFFE6F6F6),
          fontSize: 26,
          fontWeight: FontWeight.w900,
        ),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          backgroundColor: const Color(0xFF7FD6D8),
          foregroundColor: const Color(0xFF002021),
          shape: const StadiumBorder(),
          padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 14),
          textStyle: const TextStyle(fontWeight: FontWeight.w800, fontSize: 16),
        ),
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: const Color(0xFF061F21),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(22),
          borderSide: BorderSide.none,
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(22),
          borderSide: const BorderSide(color: Color(0xFF7FD6D8), width: 2),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l10n = EcosystemL10n(_locale);
    return MaterialApp(
      title: 'Ecosystem',
      debugShowCheckedModeBanner: false,
      theme: _tvMode ? _buildTvExpressiveTheme() : _buildPhoneExpressiveTheme(),
      home: Directionality(
        textDirection: l10n.textDirection,
        child: !_ready
            ? const Scaffold(body: Center(child: CircularProgressIndicator()))
            : _tvMode
                ? TvHomeScreen(
                    platformBridge: _platformBridge,
                    l10n: l10n,
                    onChangeLocale: _updateLocale,
                    onSwitchToMobile: () {
                      _applySystemChrome(false);
                      setState(() => _tvMode = false);
                    },
                  )
                : MobileHomeScreen(
                    platformBridge: _platformBridge,
                    l10n: l10n,
                    onChangeLocale: _updateLocale,
                    onSwitchToTv: () {
                      _applySystemChrome(true);
                      setState(() => _tvMode = true);
                    },
                  ),
      ),
    );
  }
}
