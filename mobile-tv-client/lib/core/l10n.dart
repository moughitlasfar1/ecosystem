import 'package:flutter/material.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';

enum AppLocale { en, fr, ar }

class EcosystemL10n {
  static const _storageKey = 'ecosystem_locale';
  static const _storage = FlutterSecureStorage();

  final AppLocale locale;

  const EcosystemL10n(this.locale);

  bool get isRtl => locale == AppLocale.ar;
  TextDirection get textDirection =>
      isRtl ? TextDirection.rtl : TextDirection.ltr;

  String get code {
    switch (locale) {
      case AppLocale.en:
        return 'en';
      case AppLocale.fr:
        return 'fr';
      case AppLocale.ar:
        return 'ar';
    }
  }

  static AppLocale fromCode(String? code) {
    switch (code?.toLowerCase()) {
      case 'fr':
        return AppLocale.fr;
      case 'ar':
        return AppLocale.ar;
      default:
        return AppLocale.en;
    }
  }

  static Future<AppLocale> loadSavedLocale() async {
    try {
      final raw = await _storage.read(key: _storageKey);
      return fromCode(raw);
    } catch (_) {
      return AppLocale.en;
    }
  }

  static Future<void> saveLocale(AppLocale loc) async {
    try {
      await _storage.write(
        key: _storageKey,
        value: EcosystemL10n(loc).code,
      );
    } catch (_) {}
  }

  String t(String key) =>
      _translations[locale]?[key] ?? _translations[AppLocale.en]![key] ?? key;

  static Set<String> get keys => _translations[AppLocale.en]!.keys.toSet();

  static bool hasKeyForAllLocales(String key) {
    return _translations[AppLocale.en]!.containsKey(key) &&
        _translations[AppLocale.fr]!.containsKey(key) &&
        _translations[AppLocale.ar]!.containsKey(key);
  }

  static const Map<AppLocale, Map<String, String>> _translations = {
    AppLocale.en: {
      'tab.pc': 'PC',
      'tab.tv': 'TV',
      'files.title': 'Files',
      'shield.encrypted': 'Encrypted',
      'shield.pair_needed': 'Pair needed',
      'shield.connect': 'Connect',
      'mesh.title': 'Ecosystem Mesh',
      'mesh.subtitle':
          'Encrypted ChaCha20-Poly1305 LAN mesh — works with PC or directly with TV.',
      'scenes.title': 'SCENES & AUTOMATION',
      'scene.home': 'Home Scene',
      'scene.movie': 'Movie Scene',
      'scene.home_toast': 'Home scene active ✓ Syncing with PC',
      'scene.movie_toast': 'Movie scene active ✓ TV Remote ready',
      'wifi.trusted_only': 'Trusted Wi-Fi only',
      'wifi.trust_current': 'Trust Current Wi-Fi',
      'lang.title': 'Language',
      'tip.files_empty':
          'Try sharing a link or photo from your phone browser directly to Ecosystem.',
      'dock.keyboard': 'Keyboard & Touchpad',
      'dock.clipboard': 'Send Clipboard',
      'dock.remote': 'TV Remote',
      'dock.files': 'Shared Files',
      'tv.pair_device': 'Pair Device',
      'tv.close_pairing': 'Close Pairing',
      'tv.pc_linked': 'PC Linked',
      'tv.pair_pc': 'Pair PC Hub',
      'tv.from_phone': 'From your phone',
      'tv.no_notifs': 'No notifications',
      'tv.from_pc': 'From your PC',
      'tv.files_touch': 'Files & Touch',
    },
    AppLocale.fr: {
      'tab.pc': 'PC',
      'tab.tv': 'TV',
      'files.title': 'Fichiers',
      'shield.encrypted': 'Chiffré',
      'shield.pair_needed': 'Associer',
      'shield.connect': 'Connecter',
      'mesh.title': 'Réseau Ecosystem',
      'mesh.subtitle':
          'Réseau local chiffré ChaCha20-Poly1305 — fonctionne avec PC et TV.',
      'scenes.title': 'SCÈNES & AUTOMATISATION',
      'scene.home': 'Scène Maison',
      'scene.movie': 'Scène Cinéma',
      'scene.home_toast': 'Scène Maison active ✓ Synchro PC',
      'scene.movie_toast': 'Scène Cinéma active ✓ Télécommande TV prête',
      'wifi.trusted_only': 'Wi-Fi de confiance uniquement',
      'wifi.trust_current': 'Approuver ce Wi-Fi',
      'lang.title': 'Langue',
      'tip.files_empty':
          'Essayez de partager un lien ou une photo depuis votre navigateur vers Ecosystem.',
      'dock.keyboard': 'Clavier & Pavé tactile',
      'dock.clipboard': 'Envoyer presse-papiers',
      'dock.remote': 'Télécommande TV',
      'dock.files': 'Fichiers partagés',
      'tv.pair_device': 'Associer',
      'tv.close_pairing': 'Fermer',
      'tv.pc_linked': 'PC connecté',
      'tv.pair_pc': 'Associer PC',
      'tv.from_phone': 'Depuis votre téléphone',
      'tv.no_notifs': 'Aucune notification',
      'tv.from_pc': 'Depuis votre PC',
      'tv.files_touch': 'Fichiers & Tactile',
    },
    AppLocale.ar: {
      'tab.pc': 'الحاسوب',
      'tab.tv': 'التلفاز',
      'files.title': 'الملفات',
      'shield.encrypted': 'مشفّر',
      'shield.pair_needed': 'يتطلب ربط',
      'shield.connect': 'اتصال',
      'mesh.title': 'شبكة Ecosystem',
      'mesh.subtitle':
          'شبكة محلية مشفّرة ChaCha20-Poly1305 تعمل مع الحاسوب والتلفاز مباشرة.',
      'scenes.title': 'الأوضاع والأتمتة',
      'scene.home': 'وضع المنزل',
      'scene.movie': 'وضع الفيلم',
      'scene.home_toast': 'وضع المنزل نشط ✓ تم تفعيل المزامنة مع الحاسوب',
      'scene.movie_toast': 'وضع الفيلم نشط ✓ ريموت التلفاز جاهز',
      'wifi.trusted_only': 'شبكات Wi-Fi الموثوقة فقط',
      'wifi.trust_current': 'الوثوق بهذه الشبكة',
      'lang.title': 'اللغة',
      'tip.files_empty':
          'جرّب مشاركة رابط أو صورة من متصفح هاتفك مباشرة إلى تطبيق Ecosystem.',
      'dock.keyboard': 'لوحة المفاتيح واللمس',
      'dock.clipboard': 'إرسال الحافظة',
      'dock.remote': 'ريموت التلفاز',
      'dock.files': 'الملفات المشتركة',
      'tv.pair_device': 'ربط جهاز',
      'tv.close_pairing': 'إغلاق الربط',
      'tv.pc_linked': 'الحاسوب متصل',
      'tv.pair_pc': 'ربط الحاسوب',
      'tv.from_phone': 'من هاتفك',
      'tv.no_notifs': 'لا توجد إشعارات',
      'tv.from_pc': 'من حاسوبك',
      'tv.files_touch': 'الملفات واللمس',
    },
  };
}
