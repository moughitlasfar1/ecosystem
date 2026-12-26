import 'dart:async';
import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../core/clipboard_bridge.dart';
import '../core/l10n.dart';
import '../core/protocol.dart';
import '../core/theme_manager.dart';
import '../core/transfer_service.dart';
import '../core/ws_client.dart';

/// Material 3 Expressive AEAD-Encrypted File Transfer Manager (`files.v2`).
/// Replaces plaintext `:8901` HTTP uploads with two-channel resumable ChaCha20-Poly1305 transfers.
class FilesScreen extends StatefulWidget {
  final PlatformBridge platformBridge;
  final TransferService? transferService;
  final DiscoveredPeer? pcPeer;
  final DiscoveredPeer? tvPeer;
  final EcosystemWsClient pcWs;
  final EcosystemWsClient tvWs;
  final List<String> pcCaps;
  final List<String> tvCaps;
  final EcosystemL10n l10n;
  final double bottomPadding;

  const FilesScreen({
    super.key,
    required this.platformBridge,
    required this.transferService,
    required this.pcPeer,
    required this.tvPeer,
    required this.pcWs,
    required this.tvWs,
    required this.pcCaps,
    required this.tvCaps,
    this.l10n = const EcosystemL10n(AppLocale.en),
    this.bottomPadding = 0.0,
  });

  @override
  State<FilesScreen> createState() => _FilesScreenState();
}

class _FilesScreenState extends State<FilesScreen> {
  StreamSubscription<List<TransferJob>>? _jobsSub;
  List<TransferJob> _jobs = [];
  String? _bannerMsg;

  @override
  void initState() {
    super.initState();
    _bindService();
  }

  @override
  void didUpdateWidget(covariant FilesScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.transferService != widget.transferService) {
      _bindService();
    }
  }

  void _bindService() {
    _jobsSub?.cancel();
    final svc = widget.transferService;
    if (svc != null) {
      _jobs = List.unmodifiable(svc.jobs);
      _jobsSub = svc.jobsStream.listen((list) {
        if (mounted) setState(() => _jobs = list);
      });
    }
  }

  @override
  void dispose() {
    _jobsSub?.cancel();
    super.dispose();
  }

  String _formatBytes(int bytes) {
    if (bytes < 0) return '';
    if (bytes < 1024) return '$bytes B';
    if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(1)} KB';
    if (bytes < 1024 * 1024 * 1024) {
      return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
    }
    return '${(bytes / (1024 * 1024 * 1024)).toStringAsFixed(2)} GB';
  }

  Future<void> _pickAndSend(String target) async {
    HapticFeedback.selectionClick();
    final svc = widget.transferService;
    if (svc == null) return;

    final peer = target == 'tv' ? widget.tvPeer : widget.pcPeer;
    final ws = target == 'tv' ? widget.tvWs : widget.pcWs;
    final caps = target == 'tv' ? widget.tvCaps : widget.pcCaps;

    if (peer == null || !ws.isEncrypted) {
      setState(() => _bannerMsg = target == 'tv'
          ? 'Pair & connect to Android TV first.'
          : 'Pair & connect to PC first.');
      return;
    }
    if (!caps.contains('files.v2')) {
      setState(() => _bannerMsg =
          'Update the ${target == 'tv' ? 'TV' : 'PC'} app to v0.5.0 for encrypted files.v2 transfers.');
      return;
    }

    try {
      final picked = await widget.platformBridge.pickFileToCache();
      if (!mounted || picked == null || picked['cancelled'] == true) return;
      final path = picked['path'] as String?;
      if (path == null || path.isEmpty) return;

      final displayName = picked['filename'] as String?;
      setState(() => _bannerMsg = 'Encrypting & streaming ${displayName ?? path}...');
      final job = await svc.sendFile(
        controlWs: ws,
        peer: peer,
        file: File(path),
        displayName: displayName,
      );
      if (job.status == TransferJobStatus.completed) {
        await widget.platformBridge.deleteCachedShareFile(path);
        await HapticFeedback.mediumImpact();
        if (mounted) {
          setState(() => _bannerMsg =
              'Verified SHA-256 · Sent ✓ ${job.fileName} (${_formatBytes(job.totalBytes)})');
          ScaffoldMessenger.of(context)
            ..hideCurrentSnackBar()
            ..showSnackBar(
              SnackBar(
                content: Text('Sent ✓ ${job.fileName}'),
                action: SnackBarAction(
                  label: 'Open',
                  textColor: Theme.of(context).colorScheme.inversePrimary,
                  onPressed: () {
                    if (!mounted) return;
                    showDialog<void>(
                      context: context,
                      builder: (ctx) => AlertDialog(
                        title: const Text('Encrypted Transfer Complete'),
                        content: Text(
                          'File: ${job.fileName}\n'
                          'Size: ${_formatBytes(job.totalBytes)}\n'
                          'Peer: ${job.peer.name}\n'
                          'Integrity: SHA-256 + ChaCha20-Poly1305 Verified ✓',
                        ),
                        actions: [
                          FilledButton(
                            onPressed: () => Navigator.pop(ctx),
                            child: const Text('Done'),
                          ),
                        ],
                      ),
                    );
                  },
                ),
              ),
            );
        }
      } else if (job.status == TransferJobStatus.failed && mounted) {
        setState(() => _bannerMsg = job.errorMessage ?? 'Transfer failed');
      }
    } catch (err) {
      if (mounted) setState(() => _bannerMsg = 'Transfer error: $err');
    }
  }

  EcosystemWsClient _wsForJob(TransferJob job) =>
      job.peer.deviceType == 'tv' ? widget.tvWs : widget.pcWs;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final pcReady = widget.pcPeer != null && widget.pcCaps.contains('files.v2');
    final tvReady = widget.tvPeer != null && widget.tvCaps.contains('files.v2');

    final pcSubtitle = widget.pcPeer == null
        ? 'PC offline'
        : (pcReady ? 'Encrypted · files.v2' : 'Update PC app to transfer');
    final tvSubtitle = widget.tvPeer == null
        ? 'TV offline'
        : (tvReady ? 'Encrypted · files.v2' : 'Update TV app to transfer');

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(
              child: _heroCard(
                icon: Icons.computer_rounded,
                title: 'Send to PC',
                subtitle: pcSubtitle,
                bg: pcReady ? cs.primary : cs.cardSurface,
                fg: pcReady ? cs.onPrimary : cs.onSurfaceVariant,
                border: pcReady ? null : cs.cardBorder,
                onTap: pcReady ? () => _pickAndSend('pc') : null,
              ),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: _heroCard(
                icon: Icons.tv_rounded,
                title: 'Send to TV',
                subtitle: tvSubtitle,
                bg: tvReady ? cs.secondaryContainer : cs.cardSurface,
                fg: tvReady ? cs.onSecondaryContainer : cs.onSurfaceVariant,
                border: tvReady ? null : cs.cardBorder,
                onTap: tvReady ? () => _pickAndSend('tv') : null,
              ),
            ),
          ],
        ),
        if (_bannerMsg != null) ...[
          const SizedBox(height: 12),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
            decoration: BoxDecoration(
              color: cs.cardSurface,
              borderRadius: BorderRadius.circular(24),
              border: Border.all(color: cs.cardBorder),
            ),
            child: Row(
              children: [
                Icon(Icons.lock_rounded, color: cs.secondary, size: 18),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    _bannerMsg!,
                    style: TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.w700,
                      color: cs.onSurface,
                    ),
                  ),
                ),
              ],
            ),
          ),
        ],
        const SizedBox(height: 16),
        Expanded(
          child: Container(
            clipBehavior: Clip.antiAlias,
            padding: EdgeInsets.fromLTRB(
              18,
              16,
              18,
              widget.bottomPadding > 0 ? 0 : 14,
            ),
            decoration: BoxDecoration(
              color: cs.cardSurface,
              borderRadius: BorderRadius.circular(36),
              border: Border.all(color: cs.cardBorder),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Encrypted Transfers',
                  style: TextStyle(
                    fontSize: 17,
                    fontWeight: FontWeight.w900,
                    letterSpacing: -0.3,
                    color: cs.onSurface,
                  ),
                ),
                const SizedBox(height: 10),
                Expanded(
                  child: _jobs.isEmpty
                      ? Padding(
                          padding: EdgeInsets.only(bottom: widget.bottomPadding),
                          child: Center(
                            child: Text(
                              widget.l10n.t('tip.files_empty'),
                              textAlign: TextAlign.center,
                              style: TextStyle(
                                color: cs.onSurfaceVariant,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                        )
                      : ListView.separated(
                          padding: EdgeInsets.only(bottom: widget.bottomPadding),
                          itemCount: _jobs.length,
                          separatorBuilder: (_, __) => const SizedBox(height: 10),
                          itemBuilder: (_, idx) => _buildJobTile(cs, _jobs[idx]),
                        ),
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildJobTile(ColorScheme cs, TransferJob job) {
    final svc = widget.transferService;
    final ws = _wsForJob(job);
    final pct = (job.progress * 100).round();

    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: cs.surfaceContainerLow,
        borderRadius: BorderRadius.circular(24),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      job.fileName,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontWeight: FontWeight.w800,
                        color: cs.onSurface,
                      ),
                    ),
                    Text(
                      '${job.peer.name} · ${_formatBytes(job.bytesTransferred)} / ${_formatBytes(job.totalBytes)} · ${job.status.name}',
                      style: TextStyle(
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                        color: cs.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
              if (job.status == TransferJobStatus.active && svc != null)
                IconButton(
                  tooltip: 'Pause',
                  onPressed: () => svc.pauseJob(job.transferId),
                  icon: Icon(Icons.pause_rounded, color: cs.primary),
                ),
              if ((job.status == TransferJobStatus.paused ||
                      job.status == TransferJobStatus.failed) &&
                  svc != null)
                IconButton(
                  tooltip: 'Resume / Retry',
                  onPressed: () => svc.resumeJob(ws, job.transferId),
                  icon: Icon(Icons.play_arrow_rounded, color: cs.secondary),
                ),
              if (job.status != TransferJobStatus.completed &&
                  job.status != TransferJobStatus.cancelled &&
                  svc != null)
                IconButton(
                  tooltip: 'Cancel',
                  onPressed: () => svc.cancelJob(ws, job.transferId),
                  icon: Icon(Icons.close_rounded, color: cs.onSurfaceVariant),
                ),
            ],
          ),
          const SizedBox(height: 8),
          ClipRRect(
            borderRadius: BorderRadius.circular(8),
            child: LinearProgressIndicator(
              value: job.progress,
              minHeight: 6,
              backgroundColor: cs.primaryContainer,
              color: job.status == TransferJobStatus.completed
                  ? cs.secondary
                  : cs.primary,
            ),
          ),
          if (job.errorMessage != null) ...[
            const SizedBox(height: 4),
            Text(
              job.errorMessage!,
              style: TextStyle(fontSize: 11, color: cs.error),
            ),
          ] else if (job.status == TransferJobStatus.active) ...[
            const SizedBox(height: 4),
            Text(
              '$pct% · ChaCha20-Poly1305 encrypted',
              style: TextStyle(fontSize: 11, color: cs.onSurfaceVariant),
            ),
          ],
        ],
      ),
    );
  }

  Widget _heroCard({
    required IconData icon,
    required String title,
    required String subtitle,
    required Color bg,
    required Color fg,
    Color? border,
    required VoidCallback? onTap,
  }) {
    return Material(
      color: bg,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(32),
        side: border != null ? BorderSide(color: border) : BorderSide.none,
      ),
      child: InkWell(
        borderRadius: BorderRadius.circular(32),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(20),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(icon, size: 30, color: fg),
              const SizedBox(height: 14),
              Text(
                title,
                style: TextStyle(
                  fontSize: 18,
                  fontWeight: FontWeight.w900,
                  letterSpacing: -0.3,
                  color: fg,
                ),
              ),
              const SizedBox(height: 2),
              Text(
                subtitle,
                style: TextStyle(
                  fontSize: 12,
                  fontWeight: FontWeight.w700,
                  color: fg.withValues(alpha: 0.78),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
