/// Pure Dart helpers for safe cross-device Handoff URLs and timestamp resume.
/// Symmetric with Rust (`desktop_notify.rs`) and Kotlin (`HandoffUrlHelper.kt`).
const _kYouTubeHosts = {
  'youtube.com',
  'www.youtube.com',
  'm.youtube.com',
  'music.youtube.com',
  'youtu.be',
};

bool isSafeHandoffWebUrl(String url) {
  final trimmed = url.trim();
  if (trimmed.isEmpty ||
      trimmed.length > 4096 ||
      trimmed.contains('\n') ||
      trimmed.contains('\r')) {
    return false;
  }
  final lower = trimmed.toLowerCase();
  return lower.startsWith('https://') || lower.startsWith('http://');
}

bool isMediaTimestampHost(String url) {
  final uri = Uri.tryParse(url.trim());
  if (uri == null || !isSafeHandoffWebUrl(url)) return false;
  final host = uri.host.toLowerCase();
  final path = uri.path.toLowerCase();
  return _kYouTubeHosts.contains(host) ||
      host == 'vimeo.com' ||
      host == 'www.vimeo.com' ||
      ((host == 'twitch.tv' || host == 'www.twitch.tv') &&
          path.startsWith('/videos/'));
}

String formatHandoffTimestamp(int positionMs) {
  if (positionMs < 0) return '0:00';
  final total = positionMs ~/ 1000;
  final h = total ~/ 3600;
  final m = (total % 3600) ~/ 60;
  final s = total % 60;
  String two(int n) => n.toString().padLeft(2, '0');
  return h > 0 ? '$h:${two(m)}:${two(s)}' : '$m:${two(s)}';
}

int? _parseDurationSecs(String raw) {
  final clean = raw.trim().toLowerCase().replaceFirst(RegExp(r's$'), '');
  final asInt = int.tryParse(clean);
  if (asInt != null && asInt >= 0) return asInt;
  final m = RegExp(r'^(?:(\d+)h)?(?:(\d+)m)?(\d+)?$').firstMatch(clean);
  if (m == null) return null;
  final h = int.tryParse(m.group(1) ?? '') ?? 0;
  final min = int.tryParse(m.group(2) ?? '') ?? 0;
  final s = int.tryParse(m.group(3) ?? '') ?? 0;
  final total = h * 3600 + min * 60 + s;
  return total > 0 ? total : null;
}

int? extractHandoffTimestampMs(String url) {
  final trimmed = url.trim();
  if (!isSafeHandoffWebUrl(trimmed)) return null;
  final uri = Uri.tryParse(trimmed);
  if (uri == null) return null;
  final qp = uri.queryParameters;
  final rawT = qp['t'] ?? qp['start'];
  if (rawT != null) {
    final secs = _parseDurationSecs(rawT);
    if (secs != null) return secs * 1000;
  }
  if (uri.fragment.startsWith('t=')) {
    final secs = _parseDurationSecs(uri.fragment.substring(2));
    if (secs != null) return secs * 1000;
  }
  return null;
}

String applyHandoffTimestamp(String url, int? positionMs) {
  final trimmed = url.trim();
  if (positionMs == null || positionMs < 1000 || !isSafeHandoffWebUrl(trimmed)) {
    return trimmed;
  }
  final secs = positionMs ~/ 1000;
  final hashIdx = trimmed.indexOf('#');
  final withoutFrag = hashIdx >= 0 ? trimmed.substring(0, hashIdx) : trimmed;
  final qIdx = withoutFrag.indexOf('?');
  final base = qIdx >= 0 ? withoutFrag.substring(0, qIdx) : withoutFrag;
  final query = qIdx >= 0 ? withoutFrag.substring(qIdx + 1) : '';

  final uri = Uri.tryParse(trimmed);
  if (uri == null) return trimmed;
  final host = uri.host.toLowerCase();
  final pathLower = uri.path.toLowerCase();

  if (_kYouTubeHosts.contains(host)) {
    final params = query
        .split('&')
        .where((p) =>
            p.isNotEmpty && !p.startsWith('t=') && !p.startsWith('start='))
        .toList()
      ..add('t=$secs');
    return '$base?${params.join('&')}';
  }

  if (host == 'vimeo.com' || host == 'www.vimeo.com') {
    return query.isNotEmpty ? '$base?$query#t=${secs}s' : '$base#t=${secs}s';
  }

  if ((host == 'twitch.tv' || host == 'www.twitch.tv') &&
      pathLower.startsWith('/videos/')) {
    final h = secs ~/ 3600;
    final m = (secs % 3600) ~/ 60;
    final s = secs % 60;
    final params = query
        .split('&')
        .where((p) => p.isNotEmpty && !p.startsWith('t='))
        .toList()
      ..add('t=${h}h${m}m${s}s');
    return '$base?${params.join('&')}';
  }

  return trimmed;
}
