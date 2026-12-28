import CryptoKit
import Foundation
import JavaScriptCore

struct ShareAgent: Decodable, Identifiable, Equatable {
  let id: String
  let pairingId: String
  let name: String
  let detail: String
  let isChief: Bool
}

struct ShareHome: Decodable, Equatable {
  let pairingId: String
  let name: String
  let status: String
  let message: String
}

struct ShareView: Decodable, Equatable {
  var homes: [ShareHome] = []
  var agents: [ShareAgent] = []
}

struct ShareOutcome: Decodable {
  let status: String
  let message: String?
  let mayHaveArrived: Bool?
}

struct SharedFile: Equatable, Identifiable {
  let id = UUID()
  let url: URL
  let name: String
  let size: Int
}

struct ShareFailure: LocalizedError {
  let errorDescription: String?
  init(_ text: String) { errorDescription = text }
}

final class ShareLink: NSObject, URLSessionWebSocketDelegate {
  var onView: (ShareView) -> Void = { _ in }
  var onProgress: (Double) -> Void = { _ in }
  var onOutcome: (ShareOutcome) -> Void = { _ in }

  private let queue = DispatchQueue(label: "codes.attn.mobile.share")
  private let context: JSContext
  private var timers: [Int: DispatchSourceTimer] = [:]
  private var sockets: [Int: URLSessionWebSocketTask] = [:]
  private var files: [FileHandle] = []
  private var onClosed: () -> Void = {}
  private lazy var session: URLSession = {
    let operations = OperationQueue()
    operations.underlyingQueue = queue
    operations.maxConcurrentOperationCount = 1
    return URLSession(configuration: .ephemeral, delegate: self, delegateQueue: operations)
  }()

  init(script: URL) throws {
    guard let context = JSContext() else { throw ShareFailure("attn could not start its link.") }
    self.context = context
    super.init()
    let source = try String(contentsOf: script, encoding: .utf8)
    queue.sync {
      context.setObject(natives(), forKeyedSubscript: "native" as NSString)
      context.evaluateScript(source, withSourceURL: script)
    }
    if let exception = context.exception { throw ShareFailure("attn could not start its link: \(exception)") }
  }

  func start(pairings: Any, deviceKeys: String, recent: Any) throws {
    let json = try Self.json(["pairings": pairings, "deviceKeys": deviceKeys, "recent": recent])
    queue.async { self.call("start", json) }
  }

  func send(agentId: String, text: String, files: [SharedFile]) throws {
    let handles = try files.map { try FileHandle(forReadingFrom: $0.url) }
    let named = files.map { ["name": $0.name, "size": $0.size] as [String: Any] }
    let json = try Self.json(["agentId": agentId, "text": text, "files": named])
    queue.async {
      self.files = handles
      self.call("send", json)
    }
  }

  func close(_ done: @escaping () -> Void) {
    queue.async {
      self.onClosed = done
      self.call("close")
    }
  }

  private static func json(_ value: Any) throws -> String {
    String(decoding: try JSONSerialization.data(withJSONObject: value), as: UTF8.self)
  }

  private func call(_ name: String, _ arguments: Any...) {
    context.objectForKeyedSubscript(name).call(withArguments: arguments)
  }

  private func natives() -> [String: Any] {
    let randomBytes: @convention(block) (Int) -> JSValue = { [unowned self] count in
      typed(Data((0..<count).map { _ in UInt8.random(in: .min ... .max) }))
    }
    let publicKey: @convention(block) (JSValue) -> JSValue = { [unowned self] key in
      typed { try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: data(key)).publicKey.rawRepresentation }
    }
    let sharedSecret: @convention(block) (JSValue, JSValue) -> JSValue = { [unowned self] key, other in
      typed {
        try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: data(key))
          .sharedSecretFromKeyAgreement(with: .init(rawRepresentation: data(other)))
          .withUnsafeBytes { Data($0) }
      }
    }
    let seal: @convention(block) (JSValue, JSValue, JSValue, JSValue) -> JSValue = { [unowned self] key, nonce, ad, plaintext in
      typed {
        let box = try ChaChaPoly.seal(
          data(plaintext), using: SymmetricKey(data: data(key)), nonce: .init(data: data(nonce)),
          authenticating: data(ad))
        return box.ciphertext + box.tag
      }
    }
    let open: @convention(block) (JSValue, JSValue, JSValue, JSValue) -> JSValue = { [unowned self] key, nonce, ad, sealed in
      typed {
        let sealed = data(sealed)
        guard sealed.count >= 16 else { throw ShareFailure("a sealed message is too short") }
        let box = try ChaChaPoly.SealedBox(
          nonce: .init(data: data(nonce)), ciphertext: sealed.dropLast(16), tag: sealed.suffix(16))
        return try ChaChaPoly.open(box, using: SymmetricKey(data: data(key)), authenticating: data(ad))
      }
    }
    let utf8: @convention(block) (String) -> JSValue = { [unowned self] in typed(Data($0.utf8)) }
    let text: @convention(block) (JSValue) -> String = { [unowned self] in String(decoding: data($0), as: UTF8.self) }
    let btoa: @convention(block) (String) -> String = { ($0.data(using: .isoLatin1) ?? Data()).base64EncodedString() }
    let atob: @convention(block) (String) -> String = { base64 in
      let padded = base64 + String(repeating: "=", count: (4 - base64.utf8.count % 4) % 4)
      return String(data: Data(base64Encoded: padded) ?? Data(), encoding: .isoLatin1) ?? ""
    }
    let startTimer: @convention(block) (Int, Double, Bool) -> Void = { [unowned self] id, ms, repeats in
      let timer = DispatchSource.makeTimerSource(queue: queue)
      timer.schedule(deadline: .now() + ms / 1000, repeating: repeats ? .milliseconds(Int(ms)) : .never)
      timer.setEventHandler { [weak self] in
        if !repeats { self?.timers.removeValue(forKey: id) }
        self?.call("timerFired", id)
      }
      timers[id] = timer
      timer.resume()
    }
    let stopTimer: @convention(block) (Int) -> Void = { [unowned self] id in
      timers.removeValue(forKey: id)?.cancel()
    }
    let openSocket: @convention(block) (Int, String) -> Void = { [unowned self] id, address in
      guard let url = URL(string: address) else { return socketEnded(id, 1006, "\(address) is no address") }
      let task = session.webSocketTask(with: url)
      task.taskDescription = String(id)
      sockets[id] = task
      receive(id, task)
      task.resume()
    }
    let sendText: @convention(block) (Int, String) -> Void = { [unowned self] id, text in
      sockets[id]?.send(.string(text)) { _ in }
    }
    let sendBytes: @convention(block) (Int, JSValue) -> Void = { [unowned self] id, bytes in
      sockets[id]?.send(.data(data(bytes))) { _ in }
    }
    let closeSocket: @convention(block) (Int) -> Void = { [unowned self] id in
      sockets[id]?.cancel(with: .normalClosure, reason: nil)
    }
    let readFile: @convention(block) (Int, Int, Int) -> String = { [unowned self] file, offset, length in
      do {
        try files[file].seek(toOffset: UInt64(offset))
        let read = try files[file].read(upToCount: length) ?? Data()
        guard read.count == length else { throw ShareFailure("The file changed while it was being sent.") }
        return read.base64EncodedString()
      } catch {
        raise(error)
        return ""
      }
    }
    let showed: @convention(block) (String) -> Void = { [unowned self] json in
      guard let view = try? JSONDecoder().decode(ShareView.self, from: Data(json.utf8)) else { return }
      DispatchQueue.main.async { self.onView(view) }
    }
    let progressed: @convention(block) (Double, Double) -> Void = { [unowned self] sent, whole in
      DispatchQueue.main.async { self.onProgress(whole == 0 ? 1 : sent / whole) }
    }
    let ended: @convention(block) (String) -> Void = { [unowned self] json in
      guard let outcome = try? JSONDecoder().decode(ShareOutcome.self, from: Data(json.utf8)) else { return }
      DispatchQueue.main.async { self.onOutcome(outcome) }
    }
    let closed: @convention(block) () -> Void = { [unowned self] in
      session.invalidateAndCancel()
      DispatchQueue.main.async(execute: onClosed)
    }
    return [
      "randomBytes": randomBytes, "x25519PublicKey": publicKey, "x25519SharedSecret": sharedSecret,
      "seal": seal, "open": open, "utf8": utf8, "text": text, "btoa": btoa, "atob": atob,
      "startTimer": startTimer, "stopTimer": stopTimer, "openSocket": openSocket, "sendText": sendText,
      "sendBytes": sendBytes, "closeSocket": closeSocket, "readFile": readFile, "showed": showed,
      "progressed": progressed, "ended": ended, "closed": closed,
    ]
  }

  private func receive(_ id: Int, _ task: URLSessionWebSocketTask) {
    task.receive { [weak self] result in
      guard let self else { return }
      queue.async {
        guard case .success(let message) = result else { return }
        switch message {
        case .string(let text): self.call("socketReceived", id, text)
        case .data(let data): self.call("socketReceived", id, self.typed(data))
        @unknown default: break
        }
        self.receive(id, task)
      }
    }
  }

  func urlSession(
    _ session: URLSession, webSocketTask task: URLSessionWebSocketTask,
    didCloseWith code: URLSessionWebSocketTask.CloseCode, reason: Data?
  ) {
    guard let id = task.taskDescription.flatMap(Int.init) else { return }
    socketEnded(id, code.rawValue, String(decoding: reason ?? Data(), as: UTF8.self))
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    guard let id = task.taskDescription.flatMap(Int.init) else { return }
    socketEnded(id, 1006, error?.localizedDescription ?? "")
  }

  private func socketEnded(_ id: Int, _ code: Int, _ reason: String) {
    guard sockets.removeValue(forKey: id) != nil else { return }
    call("socketClosed", id, code, reason)
  }

  private func data(_ value: JSValue) -> Data {
    let ref = context.jsGlobalContextRef
    guard let start = JSObjectGetTypedArrayBytesPtr(ref, value.jsValueRef, nil) else { return Data() }
    return Data(
      bytes: start + JSObjectGetTypedArrayByteOffset(ref, value.jsValueRef, nil),
      count: JSObjectGetTypedArrayByteLength(ref, value.jsValueRef, nil))
  }

  private func typed(_ data: Data) -> JSValue {
    let ref = context.jsGlobalContextRef
    let array = JSObjectMakeTypedArray(ref, kJSTypedArrayTypeUint8Array, data.count, nil)
    if let start = JSObjectGetTypedArrayBytesPtr(ref, array, nil) {
      data.copyBytes(to: start.assumingMemoryBound(to: UInt8.self), count: data.count)
    }
    return JSValue(jsValueRef: array, in: context)
  }

  private func typed(_ work: () throws -> Data) -> JSValue {
    do {
      return typed(try work())
    } catch {
      raise(error)
      return JSValue(undefinedIn: context)
    }
  }

  private func raise(_ error: Error) {
    context.exception = JSValue(newErrorFromMessage: error.localizedDescription, in: context)
  }
}
