import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import '../core/clipboard_bridge.dart';
import '../core/protocol.dart';

/// Pixel Material 3 Expressive Decentralized LAN File Sharing:
/// - `Send to PC` uploads directly to `pcPeer.host:8901`
/// - `Send to TV` uploads DIRECTLY to `tvPeer.host:8901` (works with PC OFF!),
///   automatically falling back to PC relay if only PC is online.
class FilesScreen extends StatefulWidget {
  final PlatformBridge platformBridge;
  final DiscoveredPeer? pcPeer;
  final DiscoveredPeer? tvPeer;

  const FilesScreen({
    super.key,
    required this.platformBridge,
    required this.pcPeer,
    required this.tvPeer,
  });

  @override
  State<FilesScreen> createState() => _FilesScreenState();
}

class _FilesScreenState extends State<FilesScreen> {
  bool _uploading = false;
  bool _loadingFiles = false;
  String? _bannerMsg;
  List<Map<String, dynamic>> _sharedFiles = [];

  @override
  void initState() {
    super.initState();
    _refreshFiles();
  }

  @override
  void didUpdateWidget(covariant FilesScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.pcPeer?.host != widget.pcPeer?.host ||
        oldWidget.tvPeer?.host != widget.tvPeer?.host) {
      _refreshFiles();
    }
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

  Future<void> _sendFile(String target) async {
    String? uploadHost;
    String uploadTarget = target;

    if (target == 'tv') {
      // Direct Phone -> TV transfer even when PC is completely OFF!
      if (widget.tvPeer != null) {
        uploadHost = widget.tvPeer!.host;
        uploadTarget = 'tv';
      } else if (widget.pcPeer != null) {
        uploadHost = widget.pcPeer!.host;
        uploadTarget = 'tv';
      }
    } else {
      uploadHost = widget.pcPeer?.host;
      uploadTarget = 'pc';
    }

    if (uploadHost == null || uploadHost.isEmpty) {
      setState(() => _bannerMsg =
          target == 'tv' ? 'Android TV is offline.' : 'PC is offline.');
      return;
    }

    setState(() {
      _uploading = true;
      _bannerMsg = 'Sending directly over local Wi-Fi...';
    });

    try {
      final result = await widget.platformBridge.pickAndUploadFile(
        host: uploadHost,
        target: uploadTarget,
      );
      if (!mounted) return;
      if (result == null || result['cancelled'] == true) {
        setState(() => _bannerMsg = null);
      } else {
        final name = result['filename'] ?? 'file';
        final size = (result['size_bytes'] as num?)?.toInt() ?? -1;
        setState(() {
          _bannerMsg = target == 'tv'
              ? 'Sent $name (${_formatBytes(size)}) directly to Android TV'
              : 'Sent $name (${_formatBytes(size)}) directly to PC';
        });
        await _refreshFiles();
      }
    } catch (err) {
      if (mounted) setState(() => _bannerMsg = 'Transfer failed: $err');
    } finally {
      if (mounted) setState(() => _uploading = false);
    }
  }

  Future<void> _refreshFiles() async {
    final host = widget.pcPeer?.host ?? widget.tvPeer?.host;
    if (host == null || host.isEmpty) return;
    setState(() => _loadingFiles = true);
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 4);
    try {
      final req = await client.getUrl(Uri.parse('http://$host:8901/files'));
      final resp = await req.close().timeout(const Duration(seconds: 4));
      if (resp.statusCode == 200 && mounted) {
        final body = await resp.transform(utf8.decoder).join();
        final list = (jsonDecode(body) as List)
            .map((e) => Map<String, dynamic>.from(e as Map))
            .toList();
        setState(() => _sharedFiles = list);
      }
    } catch (_) {
    } finally {
      client.close(force: true);
      if (mounted) setState(() => _loadingFiles = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final pcReady = widget.pcPeer != null;
    final tvReady = widget.tvPeer != null || widget.pcPeer != null;

    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: _heroCard(
                  icon: Icons.computer_rounded,
                  title: 'Send to PC',
                  subtitle: pcReady ? 'Direct Wi-Fi drop' : 'PC offline',
                  bg: pcReady ? cs.primaryContainer : cs.surfaceContainer,
                  fg: pcReady ? cs.onPrimaryContainer : cs.onSurfaceVariant,
                  onTap: (_uploading || !pcReady) ? null : () => _sendFile('pc'),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: _heroCard(
                  icon: Icons.tv_rounded,
                  title: 'Send to TV',
                  subtitle: widget.tvPeer != null
                      ? 'Direct to TV (no PC)'
                      : (pcReady ? 'Via PC Hub' : 'TV offline'),
                  bg: tvReady ? cs.tertiaryContainer : cs.surfaceContainer,
                  fg: tvReady ? cs.onTertiaryContainer : cs.onSurfaceVariant,
                  onTap: (_uploading || !tvReady) ? null : () => _sendFile('tv'),
                ),
              ),
            ],
          ),
          if (_uploading || _bannerMsg != null) ...[
            const SizedBox(height: 12),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
              decoration: BoxDecoration(
                color: cs.surfaceContainerHigh,
                borderRadius: BorderRadius.circular(20),
              ),
              child: Row(
                children: [
                  if (_uploading)
                    const SizedBox(
                      width: 18,
                      height: 18,
                      child: CircularProgressIndicator(strokeWidth: 2.2),
                    )
                  else
                    Icon(Icons.check_circle_rounded, color: cs.tertiary, size: 20),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Text(
                      _bannerMsg ?? 'Transferring...',
                      style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w500),
                    ),
                  ),
                ],
              ),
            ),
          ],
          const SizedBox(height: 20),
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              Text(
                widget.pcPeer != null ? 'Shared on PC' : 'Shared on TV',
                style: TextStyle(
                  fontSize: 15,
                  fontWeight: FontWeight.w700,
                  color: cs.onSurface,
                ),
              ),
              IconButton.filledTonal(
                onPressed: _loadingFiles ? null : _refreshFiles,
                icon: const Icon(Icons.refresh_rounded, size: 20),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Expanded(
            child: _sharedFiles.isEmpty
                ? Center(
                    child: Text(
                      'Files you share appear here automatically.',
                      style: TextStyle(color: cs.onSurfaceVariant),
                    ),
                  )
                : ListView.separated(
                    itemCount: _sharedFiles.length,
                    separatorBuilder: (_, __) => const SizedBox(height: 8),
                    itemBuilder: (_, idx) {
                      final item = _sharedFiles[idx];
                      final name = item['name'] as String? ?? 'file';
                      final size = (item['size_bytes'] as num?)?.toInt() ?? 0;
                      return Container(
                        decoration: BoxDecoration(
                          color: cs.surfaceContainer,
                          borderRadius: BorderRadius.circular(20),
                        ),
                        child: ListTile(
                          leading: CircleAvatar(
                            backgroundColor: cs.secondaryContainer,
                            child: Icon(
                              Icons.insert_drive_file_rounded,
                              color: cs.primary,
                              size: 20,
                            ),
                          ),
                          title: Text(
                            name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(fontWeight: FontWeight.w600),
                          ),
                          subtitle: Text(_formatBytes(size)),
                        ),
                      );
                    },
                  ),
          ),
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
    required VoidCallback? onTap,
  }) {
    return Material(
      color: bg,
      borderRadius: BorderRadius.circular(28),
      child: InkWell(
        borderRadius: BorderRadius.circular(28),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(20),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(icon, size: 32, color: fg),
              const SizedBox(height: 16),
              Text(
                title,
                style: TextStyle(
                  fontSize: 17,
                  fontWeight: FontWeight.w700,
                  color: fg,
                ),
              ),
              const SizedBox(height: 2),
              Text(
                subtitle,
                style: TextStyle(
                  fontSize: 12,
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
