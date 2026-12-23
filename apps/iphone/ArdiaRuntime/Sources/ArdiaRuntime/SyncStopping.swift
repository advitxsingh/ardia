import Foundation

nonisolated public struct SyncStopping: Codable, Hashable, Sendable {
  public static let currentVersion = 1
  public static let file = "stopping.json"
  static let files = [file, "stopping-2.json"]
  public static let mostGhosts = 16

  public var version: Int
  public var pending: SyncPairing?
  public var ghosts: [String]

  public init(pending: SyncPairing?, ghosts: [String]) {
    version = Self.currentVersion
    self.pending = pending
    self.ghosts = Self.unique(ghosts, excluding: pending?.deviceId)
  }

  public var deviceIds: [String] { (pending.map { [$0.deviceId] } ?? []) + ghosts }

  public static func unique(_ ids: [String], excluding: String?) -> [String] {
    var seen = Set<String>()
    let kept = ids.filter { $0 != excluding && LegacySyncPairing.isDeviceId($0) && seen.insert($0).inserted }
    return Array(kept.suffix(mostGhosts))
  }

  struct Slots {
    var list: SyncStopping?
    var writable: [URL] = []
    var problem: (any Error)?

    func save(_ next: SyncStopping) throws {
      guard next.pending != nil || !next.ghosts.isEmpty else { return clear() }
      if let problem, writable.isEmpty { throw problem }
      try FileManager.default.createDirectory(at: writable[0].deletingLastPathComponent(), withIntermediateDirectories: true)
      try JSONEncoder().encode(next).write(to: writable[0], options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
      for spare in writable.dropFirst() { try? FileManager.default.removeItem(at: spare) }
    }

    func clear() {
      for file in writable { try? FileManager.default.removeItem(at: file) }
    }
  }

  static func read(directory: URL) -> Slots {
    var slots = Slots()
    for file in files.map({ directory.appending(path: $0) }) {
      do {
        let handle = try FileHandle(forReadingFrom: file)
        defer { try? handle.close() }
        let stored = decode(try handle.read(upToCount: SyncPairing.largest + 1))
        slots.list = stored.map { $0.merged(over: slots.list) } ?? slots.list
        slots.writable.append(file)
      } catch let error as CocoaError where error.code == .fileNoSuchFile || error.code == .fileReadNoSuchFile {
        slots.writable.append(file)
      } catch {
        slots.problem = error
      }
    }
    return slots
  }

  private static func decode(_ data: Data?) -> SyncStopping? {
    guard let data, data.count <= SyncPairing.largest,
      let stored = try? JSONDecoder().decode(SyncStopping.self, from: data), stored.version == currentVersion
    else { return nil }
    let pending = stored.pending.flatMap { LegacySyncPairing.isDeviceId($0.deviceId) ? $0 : nil }
    return SyncStopping(pending: pending, ghosts: stored.ghosts)
  }

  private func merged(over older: SyncStopping?) -> SyncStopping {
    guard let older else { return self }
    return SyncStopping(pending: pending ?? older.pending, ghosts: older.deviceIds + ghosts)
  }

  public static func load(directory: URL) -> SyncStopping? { read(directory: directory).list }

  public static func record(_ pairing: SyncPairing, directory: URL) throws {
    let slots = read(directory: directory)
    try slots.save(SyncStopping(pending: pairing, ghosts: (slots.list?.deviceIds ?? []) + pairing.ghosts))
  }

  public static func ghost(_ ids: [String], directory: URL) throws {
    guard !ids.isEmpty else { return }
    let slots = read(directory: directory)
    try slots.save(SyncStopping(pending: slots.list?.pending, ghosts: (slots.list?.ghosts ?? []) + ids))
  }

  public static func landed(_ deviceId: String, directory: URL) throws {
    let slots = read(directory: directory)
    guard let list = slots.list, list.pending?.deviceId == deviceId else { return }
    try slots.save(SyncStopping(pending: nil, ghosts: list.ghosts))
  }
}
