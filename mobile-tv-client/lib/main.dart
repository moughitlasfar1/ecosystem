import 'package:dynamic_color/dynamic_color.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';
import 'core/clipboard_bridge.dart';
import 'core/l10n.dart';
import 'core/theme_manager.dart';
import 'mobile/mobile_home.dart';
import 'tv/tv_home.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  MediaKit.ensureInitialized();
  SystemChrome.setSystemUIOverlayStyle(
    const SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness: Brightness.dark,
      systemNavigationBarColor: Colors.transparent,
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
  final ThemeManager _themeManager = ThemeManager();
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

  Future<void> _detectFormFactor() async {
    final isTv = await _platformBridge.isAndroidTv();
    final savedLocale = await EcosystemL10n.loadSavedLocale();
    await _themeManager.load();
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
    _themeManager.dispose();
    _platformBridge.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final l10n = EcosystemL10n(_locale);
    return AnimatedBuilder(
      animation: _themeManager,
      builder: (context, _) {
        return DynamicColorBuilder(
          builder: (lightDynamic, darkDynamic) {
            final capturedColor = lightDynamic?.primary ?? darkDynamic?.primary;
            if (!_tvMode && capturedColor != null) {
              final capturedArgb =
                  (capturedColor.toARGB32() | 0xFF000000) & 0xFFFFFFFF;
              if (_themeManager.capturedDynamicSeed != capturedArgb) {
                WidgetsBinding.instance.addPostFrameCallback((_) {
                  if (mounted) {
                    _themeManager.captureDynamicSeed(
                      capturedColor,
                      emitIfChanged: true,
                    );
                  }
                });
              }
            }
            final lightTheme = _themeManager.buildThemeData(
              brightness: Brightness.light,
              dynamicScheme: lightDynamic,
              isTv: _tvMode,
            );
            final darkTheme = _themeManager.buildThemeData(
              brightness: Brightness.dark,
              dynamicScheme: darkDynamic,
              isTv: _tvMode,
            );

            return MaterialApp(
              title: 'Ecosystem',
              debugShowCheckedModeBanner: false,
              themeMode: _tvMode ? ThemeMode.dark : _themeManager.themeMode,
              theme: lightTheme,
              darkTheme: darkTheme,
              home: Builder(
                builder: (homeCtx) {
                  final cs = Theme.of(homeCtx).colorScheme;
                  final isDark = Theme.of(homeCtx).brightness == Brightness.dark;
                  final iconBrightness =
                      isDark ? Brightness.light : Brightness.dark;
                  return AnnotatedRegion<SystemUiOverlayStyle>(
                    value: SystemUiOverlayStyle(
                      statusBarColor: Colors.transparent,
                      statusBarIconBrightness: iconBrightness,
                      systemNavigationBarColor: cs.surface,
                      systemNavigationBarIconBrightness: iconBrightness,
                    ),
                    child: Directionality(
                      textDirection: l10n.textDirection,
                      child: !_ready
                          ? const Scaffold(
                              body: Center(child: CircularProgressIndicator()),
                            )
                          : _tvMode
                              ? TvHomeScreen(
                                  platformBridge: _platformBridge,
                                  l10n: l10n,
                                  themeManager: _themeManager,
                                  onChangeLocale: _updateLocale,
                                  onSwitchToMobile: () {
                                    setState(() => _tvMode = false);
                                  },
                                )
                              : MobileHomeScreen(
                                  platformBridge: _platformBridge,
                                  l10n: l10n,
                                  themeManager: _themeManager,
                                  onChangeLocale: _updateLocale,
                                  onSwitchToTv: () {
                                    setState(() => _tvMode = true);
                                  },
                                ),
                    ),
                  );
                },
              ),
            );
          },
        );
      },
    );
  }
}
