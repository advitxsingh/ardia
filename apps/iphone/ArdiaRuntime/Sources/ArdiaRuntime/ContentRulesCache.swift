import ArdiaCoreKit
import ArdiaShell
import CryptoKit
import Foundation

nonisolated final class LiveContentRules: CoreContentRules {
  let prefix: String
  let leftOut: [String: UInt64]
  private let ready: [CoreContentRuleChunk]
  private let rules: ContentRules?

  init(prefix: String, chunks: [CoreContentRuleChunk], leftOut: [String: UInt64], rules: ContentRules?) {
    self.prefix = prefix
    self.leftOut = leftOut
    ready = chunks
    self.rules = rules
  }

  func chunks() -> [CoreContentRuleChunk] { ready }

  func json(identifier: String) -> String? {
    rules?.json(identifier: identifier)
  }

  @concurrent
  func refused(in identifier: String, compiles: @MainActor (String) async -> Bool?) async -> (refused: [String], untested: [String])? {
    guard let search = rules?.search(identifier: identifier) else { return nil }
    var waiting = search.step(compiled: nil)
    while let json = waiting {
      guard let compiled = await compiles(json) else { return nil }
      waiting = search.step(compiled: compiled)
    }
    return (search.refused(), search.untested())
  }
}

nonisolated struct ContentRulesManifest: Codable, Hashable, Sendable {
  struct Chunk: Codable, Hashable, Sendable {
    var listId: String
    var identifier: String
    var version: String
    var ruleCount: UInt64
  }

  static let largest = 1024 * 1024

  var signature: String
  var system: String
  var refused: [String]
  var leftOut: [String: UInt64]
  var chunks: [Chunk]

  var coreChunks: [CoreContentRuleChunk] {
    chunks.map { CoreContentRuleChunk(listId: $0.listId, identifier: $0.identifier, version: $0.version, ruleCount: $0.ruleCount) }
  }
}

nonisolated struct ContentRulesCache: Sendable {
  let file: URL?

  static func standard() -> ContentRulesCache {
    let caches = try? FileManager.default.url(for: .cachesDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
    return ContentRulesCache(file: caches?.appending(path: "ContentRules", directoryHint: .isDirectory).appending(path: "manifest.json"))
  }

  static func signature(bundledDir: String?, lists: [CoreFilterList], coreVersion: String) -> String {
    var hasher = SHA256()
    hasher.update(data: Data(coreVersion.utf8))
    for list in lists {
      hasher.update(data: Data("\u{0}\(list.id)\u{0}".utf8))
      switch list.source {
      case .bundled:
        let path = bundledDir.map { URL(filePath: $0).appending(path: list.id + ".rules").path(percentEncoded: false) }
        let attributes = path.flatMap { try? FileManager.default.attributesOfItem(atPath: $0) }
        let size = (attributes?[.size] as? NSNumber)?.int64Value ?? -1
        let modified = (attributes?[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
        hasher.update(data: Data("b\(size)/\(modified)".utf8))
      case .filters(let text):
        hasher.update(data: Data("f".utf8))
        hasher.update(data: Data(text.utf8))
      }
    }
    return hasher.finalize().map { String(format: "%02x", $0) }.joined()
  }

  func load(signature: String) -> ContentRulesManifest? {
    read().flatMap { $0.signature == signature ? $0 : nil }
  }

  func refused(system: String) -> Set<String> {
    read().map { $0.system == system ? Set($0.refused) : [] } ?? []
  }

  private func read() -> ContentRulesManifest? {
    guard let file, let handle = try? FileHandle(forReadingFrom: file) else { return nil }
    defer { try? handle.close() }
    guard let data = try? handle.read(upToCount: ContentRulesManifest.largest + 1), data.count <= ContentRulesManifest.largest else { return nil }
    return try? JSONDecoder().decode(ContentRulesManifest.self, from: data)
  }

  func save(_ manifest: ContentRulesManifest) {
    guard let file, let data = try? JSONEncoder().encode(manifest), data.count <= ContentRulesManifest.largest else { return }
    try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    try? data.write(to: file, options: .atomic)
  }
}
