import ArdiaShell
import Foundation
import Testing
import WebKit
@testable import ArdiaRuntime
@testable import ArdiaWeb

@Suite("Rules WebKit refuses", .serialized, .timeLimit(.minutes(2)))
struct RefusedRulesTests {
  static func rule(_ kind: String, _ filter: String) -> String {
    #"{"action":{"type":"\#(kind)"},"trigger":{"url-filter":"\#(filter)"}}"#
  }

  static func writeRules(_ lines: [String], id: String, in folder: URL) throws {
    let text = Data((lines.joined(separator: "\n") + "\n").utf8)
    let packed = try (text as NSData).compressed(using: .zlib) as Data
    try packed.write(to: folder.appending(path: id + ".rules"))
  }

  @Test("A refused rule is left out alone, counted for its list and remembered at the next launch")
  func oneRefusedRule() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let folder = scratch.root.appending(path: "ContentRules", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    try Self.writeRules(
      ["b1\t" + Self.rule("block", "one"), "b1\t" + Self.rule("block", "("), "b1\t" + Self.rule("block", "two")], id: "ads", in: folder)
    try Self.writeRules(["a1\t" + Self.rule("ignore-previous-rules", "("), "b1\t" + Self.rule("block", "three")], id: "unbreak", in: folder)
    let lists = [CoreFilterList(id: "ads", source: .bundled), CoreFilterList(id: "unbreak", source: .bundled)]

    let (runtime, _) = await scratch.openRuntime()
    let source = LiveContentRuleSource(runtime: runtime, bundledDirectory: folder, lists: { lists }, exemptHosts: { [] })
    let blocker = ContentBlocker(source: source)
    let controller = WKUserContentController()
    blocker.prepare(controller, forHost: "example.test", isPrivate: false)
    await blocker.refresh(isPrivate: false)
    let installed = blocker.installedRuleIdentifiers(on: controller)
    #expect(installed.count == 2)
    #expect(source.ruleCount(for: "ads") == 3)
    #expect(source.leftOutCount(for: "ads") == 1)
    #expect(source.ruleCount(for: "unbreak") == 2)
    #expect(source.leftOutCount(for: "unbreak") == 1)
    await runtime.close()

    let (relaunched, _) = await scratch.openRuntime()
    let path = folder.path(percentEncoded: false)
    let saved = try #require(try await relaunched.contentRules(bundledDir: path, lists: lists) as? LiveContentRules)
    #expect(saved.chunks().map { $0.identifier + "-" + $0.version } == installed)
    #expect(saved.chunks().allSatisfy { saved.json(identifier: $0.identifier) == nil })
    #expect(saved.leftOut == ["ads": 1, "unbreak": 1])

    let more = lists + [CoreFilterList(id: "mine", source: .filters(text: "||ads.example^\n"))]
    let edited = try #require(try await relaunched.contentRules(bundledDir: path, lists: more) as? LiveContentRules)
    #expect(edited.leftOut == ["ads": 1, "unbreak": 1])
    #expect(Set(installed).isSubset(of: edited.chunks().map { $0.identifier + "-" + $0.version }))
    await relaunched.close()
    for identifier in installed {
      try? await WKContentRuleListStore.default()?.removeContentRuleList(forIdentifier: identifier)
    }
  }
}
