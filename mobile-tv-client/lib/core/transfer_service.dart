import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';
import 'package:cryptography/cryptography.dart';
import 'package:uuid/uuid.dart';
import 'package:web_socket_channel/io.dart';
import 'pairing_service.dart';
import 'protocol.dart';
import 'secure_channel.dart';
import 'ws_client.dart';

enum TransferJobStatus { queued, offering, active, paused, completed, failed, cancelled }

class TransferJob {
  final String transferId;
  final String filePath;
  final String fileName;
  final int totalBytes;
  final DiscoveredPeer peer;
  int bytesTransferred;
  TransferJobStatus status;
  String? errorMessage;

  TransferJob({
    required this.transferId,
    required this.filePath,
    required this.fileName,
    required this.totalBytes,
    required this.peer,
    this.bytesTransferred = 0,
    this.status = TransferJobStatus.queued,
    this.errorMessage,
  });

  double get progress =>
      totalBytes > 0 ? (bytesTransferred / totalBytes).clamp(0.0, 1.0) : 0.0;
}

/// M2: Two-channel AEAD-encrypted resumable file transfer manager (`files.v2`).
///
/// Control messages (`transfer_offer`, `transfer_accept`, `transfer_cancel`) run over
/// the existing authenticated control WebSocket; bulk data opens a second authenticated
/// WebSocket to the same `:8900` listener and streams raw binary AEAD frames
/// `[u32 counter (BE)][ChaCha20-Poly1305 ciphertext]`.
class TransferService {
  static const int chunkSize = 256 * 1024;
  static const _uuid = Uuid();
  static final _sha256 = Sha256();

  final String deviceId;
  final PairingService pairing;
  final List<TransferJob> jobs = [];
  final StreamController<List<TransferJob>> _jobsController =
      StreamController<List<TransferJob>>.broadcast();
  final Map<String, bool> _cancelledIds = {};
  final Map<String, bool> _pausedIds = {};

  Stream<List<TransferJob>> get jobsStream => _jobsController.stream;

  TransferService({required this.deviceId, required this.pairing});

  void _emit() {
    if (!_jobsController.isClosed) {
      _jobsController.add(List.unmodifiable(jobs));
    }
  }

  Future<TransferJob> sendFile({
    required EcosystemWsClient controlWs,
    required DiscoveredPeer peer,
    required File file,
  }) async {
    final size = await file.length();
    final name = file.uri.pathSegments.isNotEmpty
        ? file.uri.pathSegments.last
        : 'file.bin';
    final job = TransferJob(
      transferId: _uuid.v4(),
      filePath: file.path,
      fileName: name,
      totalBytes: size,
      peer: peer,
      status: TransferJobStatus.offering,
    );
    jobs.insert(0, job);
    _emit();

    await _runUploadJob(controlWs, job);
    return job;
  }

  void pauseJob(String transferId) {
    _pausedIds[transferId] = true;
    final job = _findJob(transferId);
    if (job != null && job.status == TransferJobStatus.active) {
      job.status = TransferJobStatus.paused;
      _emit();
    }
  }

  Future<void> resumeJob(EcosystemWsClient controlWs, String transferId) async {
    final job = _findJob(transferId);
    if (job == null) return;
    _pausedIds.remove(transferId);
    _cancelledIds.remove(transferId);
    job.errorMessage = null;
    job.status = TransferJobStatus.offering;
    _emit();
    await _runUploadJob(controlWs, job);
  }

  void cancelJob(EcosystemWsClient controlWs, String transferId) {
    _cancelledIds[transferId] = true;
    controlWs.send(
      EcosystemMessage.transferCancel(
        deviceId: deviceId,
        transferId: transferId,
        reason: 'Cancelled by user',
      ),
    );
    final job = _findJob(transferId);
    if (job != null) {
      job.status = TransferJobStatus.cancelled;
      _emit();
    }
  }

  TransferJob? _findJob(String transferId) {
    for (final j in jobs) {
      if (j.transferId == transferId) return j;
    }
    return null;
  }

  Future<void> _runUploadJob(
    EcosystemWsClient controlWs,
    TransferJob job,
  ) async {
    try {
      // 1) Offer on control channel and wait for transfer_accept { offset }
      final offerCompleter = Completer<int>();
      late StreamSubscription sub;
      sub = controlWs.incoming.listen((msg) {
        if (msg.type == 'transfer_accept' &&
            msg.fields['transfer_id'] == job.transferId) {
          if (!offerCompleter.isCompleted) {
            offerCompleter.complete((msg.fields['offset'] as num).toInt());
          }
        } else if (msg.type == 'transfer_reject' &&
            msg.fields['transfer_id'] == job.transferId) {
          if (!offerCompleter.isCompleted) {
            offerCompleter.completeError(
              StateError((msg.fields['reason'] as String?) ?? 'Transfer rejected'),
            );
          }
        } else if (msg.type == 'error') {
          if (!offerCompleter.isCompleted) {
            offerCompleter.completeError(
              StateError('${msg.fields['code']}: ${msg.fields['message']}'),
            );
          }
        }
      });

      controlWs.send(
        EcosystemMessage.transferOffer(
          deviceId: deviceId,
          transferId: job.transferId,
          name: job.fileName,
          size: job.totalBytes,
          chunkSize: chunkSize,
          direction: 'upload',
        ),
      );

      final offset = await offerCompleter.future.timeout(
        const Duration(seconds: 50),
      );
      await sub.cancel();

      job.bytesTransferred = offset;
      job.status = TransferJobStatus.active;
      _emit();

      // 2) Open second authenticated/encrypted WebSocket for bulk binary chunks
      await _streamBulkUpload(job, offset);
    } catch (err) {
      if (job.status != TransferJobStatus.paused &&
          job.status != TransferJobStatus.cancelled) {
        job.status = TransferJobStatus.failed;
        job.errorMessage = err.toString();
        _emit();
      }
    }
  }

  Future<void> _streamBulkUpload(TransferJob job, int offset) async {
    final ws = IOWebSocketChannel.connect(
      job.peer.wsUri,
      connectTimeout: const Duration(seconds: 5),
    );
    await ws.ready;

    final iterator = StreamIterator(ws.stream);
    try {
      // Read beacon + auth_challenge
      if (!await iterator.moveNext()) throw StateError('Bulk socket closed early');
      if (!await iterator.moveNext()) throw StateError('Missing auth_challenge');
      final chMsg = EcosystemMessage.fromJson(
        jsonDecode(iterator.current as String) as Map<String, dynamic>,
      );
      if (chMsg.type != 'auth_challenge') {
        throw StateError('Expected auth_challenge, got ${chMsg.type}');
      }

      final srvNonce = base64Decode(chMsg.fields['nonce'] as String);
      final srvEph = base64Decode(chMsg.fields['ephemeral_pubkey'] as String);
      final srvPubB64 = chMsg.fields['server_pubkey'] as String;
      final srvPub = base64Decode(srvPubB64);
      final srvSig = chMsg.fields['server_signature'] as String;

      final srvProto = ProtocolVersion.tryFromJson(chMsg.fields['proto']);
      final srvCaps = (chMsg.fields['caps'] as List?)?.cast<String>();
      final srvHelloHash = (srvProto != null && srvCaps != null)
          ? await SecureChannelDart.helloCapsHash(srvProto, srvCaps)
          : null;

      final okSig = await SecureChannelDart.verifyServerHandshake(
        serverDeviceId: chMsg.deviceId,
        serverPubKeyB64: srvPubB64,
        serverNonce: srvNonce,
        serverEphemeralPub: srvEph,
        serverSignatureB64: srvSig,
        serverHelloHash: srvHelloHash,
      );
      if (!okSig) throw StateError('Bulk server handshake signature failed');

      final pinned = await pairing.getPinnedPeerPublicKey(chMsg.deviceId);
      if (pinned != null && pinned != srvPubB64) {
        throw StateError('Bulk server identity key mismatch');
      }

      final cliHelloHash = await SecureChannelDart.helloCapsHash(
        ProtocolVersion.current,
        kDefaultClientCaps,
      );
      final (sec, cliEphB64, cliNonceB64) =
          await SecureChannelDart.establishClientChannel(
        serverDeviceId: chMsg.deviceId,
        serverEd25519Pub: srvPub,
        serverNonce: srvNonce,
        serverX25519Pub: srvEph,
        serverHelloHash: srvHelloHash,
        clientHelloHash: srvHelloHash != null ? cliHelloHash : null,
      );

      ws.sink.add(
        EcosystemMessage.keyExchange(
          deviceId: deviceId,
          ephemeralPubkey: cliEphB64,
          clientNonce: cliNonceB64,
          proto: ProtocolVersion.current,
          caps: kDefaultClientCaps,
        ).encode(),
      );

      Future<void> sendEnc(EcosystemMessage msg) async {
        final (c, ct) = await sec.encryptText(msg.encode());
        ws.sink.add(
          EcosystemMessage.encryptedFrame(
            deviceId: deviceId,
            counter: c,
            ciphertext: ct,
          ).encode(),
        );
      }

      Future<EcosystemMessage> recvEnc() async {
        if (!await iterator.moveNext()) {
          throw StateError('Bulk socket closed while awaiting reply');
        }
        final outer = EcosystemMessage.fromJson(
          jsonDecode(iterator.current as String) as Map<String, dynamic>,
        );
        final pt = await sec.decryptText(
          (outer.fields['counter'] as num).toInt(),
          outer.fields['ciphertext'] as String,
        );
        return EcosystemMessage.fromJson(jsonDecode(pt) as Map<String, dynamic>);
      }

      // Mutual auth
      final sig = await pairing.signBytesBase64(sec.channelBinding);
      await sendEnc(
        EcosystemMessage.authResponse(deviceId: deviceId, signature: sig),
      );
      final authRes = await recvEnc();
      if (authRes.type != 'auth_result' || authRes.fields['authenticated'] != true) {
        throw StateError('Bulk authentication failed');
      }

      // Open bulk upload at resume offset
      await sendEnc(
        EcosystemMessage.transferOpen(
          deviceId: deviceId,
          transferId: job.transferId,
          direction: 'upload',
          offset: offset,
        ),
      );
      final openReply = await recvEnc();
      if (openReply.type != 'transfer_accept') {
        throw StateError('Bulk open rejected: ${openReply.fields}');
      }

      // Compute full-file SHA-256 and stream remaining bytes from `offset`
      final raf = await File(job.filePath).open();
      try {
        final sink = _sha256.newHashSink();
        var pos = 0;
        while (pos < offset) {
          final toRead = (offset - pos) < chunkSize ? (offset - pos) : chunkSize;
          final pre = await raf.read(toRead);
          if (pre.isEmpty) break;
          sink.add(pre);
          pos += pre.length;
        }

        while (true) {
          if (_cancelledIds[job.transferId] == true) {
            job.status = TransferJobStatus.cancelled;
            _emit();
            return;
          }
          if (_pausedIds[job.transferId] == true) {
            job.status = TransferJobStatus.paused;
            _emit();
            return;
          }

          final chunk = await raf.read(chunkSize);
          if (chunk.isEmpty) break;
          sink.add(chunk);

          final (counter, ct) = await sec.sealBytes(chunk);
          final frame = Uint8List(4 + ct.length);
          ByteData.sublistView(frame, 0, 4).setUint32(0, counter, Endian.big);
          frame.setRange(4, 4 + ct.length, ct);
          ws.sink.add(frame);

          job.bytesTransferred += chunk.length;
          _emit();
        }

        sink.close();
        final digest = await sink.hash();
        final shaHex = digest.bytes
            .map((b) => b.toRadixString(16).padLeft(2, '0'))
            .join();

        await sendEnc(
          EcosystemMessage.transferDone(
            deviceId: deviceId,
            transferId: job.transferId,
            totalBytes: job.totalBytes,
            sha256: shaHex,
          ),
        );
        final doneReply = await recvEnc();
        if (doneReply.type == 'transfer_done') {
          job.status = TransferJobStatus.completed;
          job.bytesTransferred = job.totalBytes;
          _emit();
        } else {
          throw StateError('Finalize error: ${doneReply.fields}');
        }
      } finally {
        await raf.close();
      }
    } finally {
      await iterator.cancel();
      await ws.sink.close();
    }
  }

  Future<void> dispose() async {
    await _jobsController.close();
  }
}
