import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';
import 'core/clipboard_bridge.dart';
import 'mobile/mobile_home.dart';
import 'tv/tv_home.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  MediaKit.ensureInitialized();
  SystemChrome.setSystemUIOverlayStyle(
    const SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      systemNavigationBarColor: Color(0xFF161A23),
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

  @override
  void initState() {
    super.initState();
    _detectFormFactor();
  }

  Future<void> _detectFormFactor() async {
    final isTv = await _platformBridge.isAndroidTv();
    if (mounted) {
      setState(() {
        _tvMode = isTv;
        _ready = true;
      });
    }
  }

  @override
  void dispose() {
    _platformBridge.dispose();
    super.dispose();
  }

  ThemeData _buildPixelExpressiveTheme() {
    const seed = Color(0xFFA8C7FA);
    final baseScheme = ColorScheme.fromSeed(
      seedColor: seed,
      brightness: Brightness.dark,
    ).copyWith(
      surface: const Color(0xFF10131A),
      surfaceContainerLow: const Color(0xFF161A23),
      surfaceContainer: const Color(0xFF1C222E),
      surfaceContainerHigh: const Color(0xFF252D3D),
      surfaceContainerHighest: const Color(0xFF30394D),
      primary: const Color(0xFFA8C7FA),
      onPrimary: const Color(0xFF062E6F),
      primaryContainer: const Color(0xFF1F3B6E),
      onPrimaryContainer: const Color(0xFFD3E3FD),
      secondaryContainer: const Color(0xFF2A3346),
      onSecondaryContainer: const Color(0xFFD8E2F8),
      tertiary: const Color(0xFF6DD58C),
      tertiaryContainer: const Color(0xFF143624),
      onTertiaryContainer: const Color(0xFFC4EED0),
    );

    return ThemeData(
      useMaterial3: true,
      brightness: Brightness.dark,
      colorScheme: baseScheme,
      scaffoldBackgroundColor: baseScheme.surface,
      appBarTheme: AppBarTheme(
        backgroundColor: baseScheme.surface,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        titleTextStyle: TextStyle(
          color: baseScheme.onSurface,
          fontSize: 22,
          fontWeight: FontWeight.w700,
          letterSpacing: -0.4,
        ),
      ),
      navigationBarTheme: NavigationBarThemeData(
        backgroundColor: baseScheme.surfaceContainerLow,
        indicatorColor: baseScheme.primaryContainer,
        height: 74,
        labelBehavior: NavigationDestinationLabelBehavior.alwaysShow,
        labelTextStyle: WidgetStateProperty.resolveWith(
          (states) => TextStyle(
            fontSize: 12,
            fontWeight: states.contains(WidgetState.selected)
                ? FontWeight.w700
                : FontWeight.w500,
            color: states.contains(WidgetState.selected)
                ? baseScheme.onSurface
                : baseScheme.onSurfaceVariant,
          ),
        ),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          shape: const StadiumBorder(),
          padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 13),
          textStyle: const TextStyle(fontWeight: FontWeight.w600, fontSize: 14),
        ),
      ),
      cardTheme: CardThemeData(
        color: baseScheme.surfaceContainer,
        elevation: 0,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
      ),
      dialogTheme: DialogThemeData(
        backgroundColor: baseScheme.surfaceContainer,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(28)),
      ),
      bottomSheetTheme: BottomSheetThemeData(
        backgroundColor: baseScheme.surfaceContainerLow,
        shape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(top: Radius.circular(32)),
        ),
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: baseScheme.surfaceContainerLow,
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(24),
          borderSide: BorderSide.none,
        ),
        contentPadding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Ecosystem',
      debugShowCheckedModeBanner: false,
      theme: _buildPixelExpressiveTheme(),
      home: !_ready
          ? const Scaffold(body: Center(child: CircularProgressIndicator()))
          : _tvMode
              ? TvHomeScreen(
                  platformBridge: _platformBridge,
                  onSwitchToMobile: () => setState(() => _tvMode = false),
                )
              : MobileHomeScreen(
                  platformBridge: _platformBridge,
                  onSwitchToTv: () => setState(() => _tvMode = true),
                ),
    );
  }
}
