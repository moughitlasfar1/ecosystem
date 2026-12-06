import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ecosystem_mobile_tv_client/core/l10n.dart';

void main() {
  test('All l10n keys exist across English, French, and Arabic', () {
    expect(EcosystemL10n.keys.isNotEmpty, isTrue);
    for (final key in EcosystemL10n.keys) {
      expect(
        EcosystemL10n.hasKeyForAllLocales(key),
        isTrue,
        reason: 'Missing translation for key: $key',
      );
      for (final loc in AppLocale.values) {
        expect(EcosystemL10n(loc).t(key).trim().isNotEmpty, isTrue);
      }
    }
  });

  test('Arabic locale enforces RTL directionality and Latin locales enforce LTR', () {
    const ar = EcosystemL10n(AppLocale.ar);
    const fr = EcosystemL10n(AppLocale.fr);
    const en = EcosystemL10n(AppLocale.en);

    expect(ar.isRtl, isTrue);
    expect(ar.textDirection, TextDirection.rtl);
    expect(fr.isRtl, isFalse);
    expect(fr.textDirection, TextDirection.ltr);
    expect(en.isRtl, isFalse);
    expect(en.textDirection, TextDirection.ltr);
    expect(EcosystemL10n.fromCode('AR'), AppLocale.ar);
    expect(EcosystemL10n.fromCode('fr'), AppLocale.fr);
    expect(EcosystemL10n.fromCode('unknown'), AppLocale.en);
  });
}
