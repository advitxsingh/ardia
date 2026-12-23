import ArdiaCoreKit
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import Foundation
import Observation
import os

@Observable
public final class LiveContentRuleSource: ContentRuleSource {
  static let myFiltersId = "my-filters"
  private static let log = Logger(subsystem: AppIdentity.current.bundleRoot, category: "blocker")

  private let runtime: CoreRuntime
  private let bundledDirectory: URL?
  private let lists: () async -> [CoreFilterList]
  private let exemptHosts: () -> [String]
  private var rules: LiveContentRules?
  private var installed: Set<String>?
  @ObservationIgnored private var newestCall: UInt64 = 0

  init(runtime: CoreRuntime, bundledDirectory: URL?, lists: @escaping () async -> [CoreFilterList], exemptHosts: @escaping () -> [String]) {
    self.runtime = runtime
    self.bundledDirectory = bundledDirectory
    self.lists = lists
    self.exemptHosts = exemptHosts
  }

  public var storePrefix: String? { rules?.prefix }

  public func ruleLists(isPrivate: Bool) async -> [ContentRuleListSpec] {
    newestCall &+= 1
    let call = newestCall
    guard await runtime.openedClient() != nil else {
      rules = nil
      return []
    }
    let wanted = await lists()
    guard !wanted.isEmpty else {
      rules = nil
      return []
    }
    do {
      let made = try await runtime.contentRules(bundledDir: bundledDirectory?.path(percentEncoded: false), lists: wanted) as? LiveContentRules
      guard call == newestCall else { return [] }
      if made !== rules { (rules, installed) = (made, nil) }
    } catch {
      return []
    }
    return (rules?.chunks() ?? []).compactMap { ContentRuleListSpec(identifier: $0.identifier, version: $0.version, json: "") }
  }

  public func json(for identifier: String) async -> String? {
    rules?.json(identifier: identifier)
  }

  public func refusedRules(in identifier: String, compiles: @MainActor (String) async -> Bool?) async -> (refused: [String], untested: [String])? {
    guard let search = await rules?.search(identifier: identifier) else { return nil }
    var waiting = await search.next(after: nil)
    while let json = waiting {
      guard let compiled = await compiles(json) else { return nil }
      waiting = await search.next(after: compiled)
    }
    return (search.refused(), search.untested())
  }

  public func leaveOut(refused: [String], untested: [String]) {
    runtime.leaveOut(refused: refused, untested: untested)
  }

  public func finished(installed: Set<String>) {
    if self.installed != installed { self.installed = installed }
    guard let rules else { return }
    for id in Set(rules.chunks().map(\.listId)).union(rules.leftOut.keys).sorted() where leftOutCount(for: id) > 0 {
      Self.log.notice("\(self.leftOutCount(for: id), privacy: .public) rules of \(id, privacy: .public) are left out")
    }
  }

  public func blockersEnabled(forHost host: String?, isPrivate: Bool) -> Bool {
    guard let host, !host.isEmpty else { return true }
    return SiteBlockers(host: host, trustedHosts: exemptHosts()).enabled
  }

  func ruleCount(for listId: String) -> Int? {
    let found = chunks(of: listId, installed: true)
    guard !found.isEmpty else { return nil }
    return Int(clamping: found.reduce(UInt64(0)) { $0 + $1.ruleCount })
  }

  func leftOutCount(for listId: String) -> Int {
    Int(clamping: chunks(of: listId, installed: false).reduce(rules?.leftOut[listId] ?? 0) { $0 + $1.ruleCount })
  }

  private func chunks(of listId: String, installed wanted: Bool) -> [CoreContentRuleChunk] {
    (rules?.chunks() ?? []).filter { chunk in
      chunk.listId == listId && (installed?.contains(chunk.identifier + "-" + chunk.version) ?? true) == wanted
    }
  }
}
