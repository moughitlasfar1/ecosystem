import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../core/clipboard_bridge.dart';
import '../core/protocol.dart';

/// Material 3 Expressive Decentralized LAN File Sharing harmonized with Phone.dc.html.
class FilesScreen extends StatefulWidget {
  final PlatformBridge platformBridge;
  final DiscoveredPeer? pcPeer;
  final DiscoveredPeer? tvPeer;
  final String? pcSessionToken;
  final String? tvSessionToken;

  const FilesScreen({
    super.key,
    required this.platformBridge,
    required this.pcPeer,
    required this.tvPeer,
    required this.pcSessionToken,
    required this.tvSessionToken,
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
        oldWidget.tvPeer?.host != widget.tvPeer?.host ||
        oldWidget.pcSessionToken != widget.pcSessionToken ||
        oldWidget.tvSessionToken != widget.tvSessionToken) {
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
    HapticFeedback.selectionClick();
    String? uploadHost;
    String? authToken;
    String uploadTarget = target;

    if (target == 'tv') {
      if (widget.tvPeer != null && widget.tvSessionToken != null) {
        uploadHost = widget.tvPeer!.host;
        authToken = widget.tvSessionToken;
        uploadTarget = 'tv';
      } else if (widget.pcPeer != null && widget.pcSessionToken != null) {
        uploadHost = widget.pcPeer!.host;
        authToken = widget.pcSessionToken;
        uploadTarget = 'tv';
      }
    } else {
      uploadHost = widget.pcPeer?.host;
      authToken = widget.pcSessionToken;
      uploadTarget = 'pc';
    }

    if (uploadHost == null ||
        uploadHost.isEmpty ||
        authToken == null ||
        authToken.isEmpty) {
      setState(() => _bannerMsg = target == 'tv'
          ? 'Pair & authenticate with TV or PC first.'
          : 'Pair & authenticate with PC first.');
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
        authToken: authToken,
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
    final String? host;
    final String? token;
    if (widget.pcPeer != null && widget.pcSessionToken != null) {
      host = widget.pcPeer!.host;
      token = widget.pcSessionToken;
    } else if (widget.tvPeer != null && widget.tvSessionToken != null) {
      host = widget.tvPeer!.host;
      token = widget.tvSessionToken;
    } else {
      return;
    }
    if (host.isEmpty || token == null || token.isEmpty) return;

    setState(() => _loadingFiles = true);
    final client = HttpClient()..connectionTimeout = const Duration(seconds: 4);
    try {
      final req = await client.getUrl(Uri.parse('http://$host:8901/files'));
      req.headers.set(HttpHeaders.authorizationHeader, 'Bearer $token');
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
    final pcReady = widget.pcPeer != null;
    final tvReady = widget.tvPeer != null || widget.pcPeer != null;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(
              child: _heroCard(
                icon: Icons.computer_rounded,
                title: 'Send to PC',
                subtitle: pcReady ? 'Direct Wi-Fi drop' : 'PC offline',
                bg: pcReady ? const Color(0xFFA63B1F) : Colors.white,
                fg: pcReady ? Colors.white : const Color(0xFF9C7B70),
                onTap: (_uploading || !pcReady) ? null : () => _sendFile('pc'),
              ),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: _heroCard(
                icon: Icons.tv_rounded,
                title: 'Send to TV',
                subtitle: widget.tvPeer != null
                    ? 'Direct to TV'
                    : (pcReady ? 'Via PC Hub' : 'TV offline'),
                bg: tvReady ? const Color(0xFFBDF0F1) : Colors.white,
                fg: tvReady ? const Color(0xFF004F51) : const Color(0xFF9C7B70),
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
              color: Colors.white,
              borderRadius: BorderRadius.circular(24),
            ),
            child: Row(
              children: [
                if (_uploading)
                  const SizedBox(
                    width: 18,
                    height: 18,
                    child: CircularProgressIndicator(
                      strokeWidth: 2.4,
                      color: Color(0xFFA63B1F),
                    ),
                  )
                else
                  const Icon(
                    Icons.check_circle_rounded,
                    color: Color(0xFF00696B),
                    size: 20,
                  ),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(
                    _bannerMsg ?? 'Transferring...',
                    style: const TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.w700,
                      color: Color(0xFF3A0B00),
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
            padding: const EdgeInsets.fromLTRB(18, 14, 18, 14),
            decoration: BoxDecoration(
              color: Colors.white,
              borderRadius: BorderRadius.circular(36),
            ),
            child: Column(
              children: [
                Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: [
                    Text(
                      widget.pcPeer != null ? 'Shared on PC' : 'Shared on TV',
                      style: const TextStyle(
                        fontSize: 17,
                        fontWeight: FontWeight.w900,
                        letterSpacing: -0.3,
                        color: Color(0xFF3A0B00),
                      ),
                    ),
                    IconButton(
                      style: IconButton.styleFrom(
                        backgroundColor: const Color(0xFFFFF1EC),
                        foregroundColor: const Color(0xFFA63B1F),
                      ),
                      onPressed: _loadingFiles ? null : _refreshFiles,
                      icon: const Icon(Icons.refresh_rounded, size: 20),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                Expanded(
                  child: _sharedFiles.isEmpty
                      ? const Center(
                          child: Text(
                            'Files you share appear here automatically.',
                            style: TextStyle(
                              color: Color(0xFF6B4A3F),
                              fontWeight: FontWeight.w600,
                            ),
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
                                color: const Color(0xFFFFF8F5),
                                borderRadius: BorderRadius.circular(22),
                              ),
                              child: ListTile(
                                leading: Container(
                                  width: 42,
                                  height: 42,
                                  decoration: BoxDecoration(
                                    color: const Color(0xFFFFDBD0),
                                    borderRadius: BorderRadius.circular(14),
                                  ),
                                  child: const Icon(
                                    Icons.insert_drive_file_rounded,
                                    color: Color(0xFFA63B1F),
                                    size: 20,
                                  ),
                                ),
                                title: Text(
                                  name,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(
                                    fontWeight: FontWeight.w800,
                                    color: Color(0xFF3A0B00),
                                  ),
                                ),
                                subtitle: Text(
                                  _formatBytes(size),
                                  style: const TextStyle(
                                    fontWeight: FontWeight.w600,
                                    color: Color(0xFF6B4A3F),
                                  ),
                                ),
                              ),
                            );
                          },
                        ),
                ),
              ],
            ),
          ),
        ),
      ],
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
      borderRadius: BorderRadius.circular(32),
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
