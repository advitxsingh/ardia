import Foundation
import Network
import Testing
import WebKit
@testable import ArdiaWeb

private final class SilentServer {
  let listener: NWListener
  var connections: [NWConnection] = []
  var answers = false
  var asked: [String] = []

  init() async throws {
    listener = try NWListener(using: .tcp, on: .any)
    listener.newConnectionHandler = { [weak self] connection in
      MainActor.assumeIsolated { self?.accept(connection) }
    }
    let states = AsyncStream<NWListener.State> { continuation in
      listener.stateUpdateHandler = { continuation.yield($0) }
    }
    listener.start(queue: .main)
    for await state in states {
      if case .ready = state { return }
      if case .failed(let error) = state { throw error }
    }
  }

  func accept(_ connection: NWConnection) {
    connections.append(connection)
    connection.start(queue: .main)
    connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] data, _, _, _ in
      let words = String(decoding: data ?? Data(), as: UTF8.self).split(separator: " ")
      guard MainActor.assumeIsolated({
        self?.asked += words.dropFirst().prefix(1).map { String($0) }
        return self?.answers == true
      }) else { return }
      let answer = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 4\r\nConnection: close\r\n\r\nPage"
      connection.send(content: Data(answer.utf8), completion: .contentProcessed { _ in connection.cancel() })
    }
  }

  func stop() {
    listener.cancel()
    for connection in connections { connection.cancel() }
  }
}

@Suite("Stop before WebKit reports that a load started", .serialized, .timeLimit(.minutes(1)))
struct StopBeforeStartTests {
  static func until(_ what: String, _ isTrue: () -> Bool) async throws {
    let deadline = Date.now.addingTimeInterval(10)
    while Date.now < deadline, !isTrue() { try await Task.sleep(for: .milliseconds(2)) }
    try #require(isTrue(), "timed out waiting for \(what)")
  }

  private static func browse(_ steps: (SilentServer, WebTab, WKWebView, URL) async throws -> Void) async throws {
    let server = try await SilentServer()
    defer { server.stop() }
    let session = ClearOnLeavingTests.session(in: nil)
    let tab = WebTab(id: "stopped", isPrivate: false, url: nil, title: "", session: session)
    tab.makeLive()
    defer { withExtendedLifetime(session) { tab.discard() } }
    let view = try #require(tab.webView)
    let port = try #require(server.listener.port).rawValue
    try await steps(server, tab, view, try #require(URL(string: "http://127.0.0.1:\(port)/")))
  }

  @Test("Back after a Stop keeps Forward")
  func backKeepsForward() async throws {
    try await Self.browse { server, tab, view, first in
      server.answers = true
      let second = first.appending(path: "second")
      let otherSite = try #require(URL(string: first.absoluteString.replacing("127.0.0.1", with: "localhost")))
      for page in [first, second] {
        tab.load(page)
        try await Self.until("\(page) to open") { tab.lastCommittedURL == page && !tab.state.isLoading }
      }
      server.answers = false
      tab.load(otherSite)
      try await Task.sleep(for: .milliseconds(20))
      #expect(tab.lastCommittedURL == second)
      tab.stopLoading()
      server.answers = true
      tab.goBack()
      try await Self.until("the first page") { tab.lastCommittedURL == first && !tab.state.isLoading }
      #expect(view.backForwardList.currentItem?.url == first)
      #expect(view.backForwardList.forwardList.map(\.url) == [second])
    }
  }

  @Test("Stop ends a link opened after Back within the page")
  func linkAfterBackWithinPage() async throws {
    try await Self.browse { server, tab, view, page in
      server.answers = true
      tab.load(page)
      try await Self.until("the page to open") { tab.lastCommittedURL == page && !tab.state.isLoading }
      _ = try await view.evaluateJavaScript("history.pushState({}, '', '/moved'); 1")
      try await Self.until("the move") { view.url?.path() == "/moved" && view.canGoBack }
      tab.goBack()
      try await Self.until("Back within the page") { view.url == page && !view.isLoading }
      server.answers = false
      _ = try await view.evaluateJavaScript("location.href = '/slow'; 1")
      try await Self.until("the link to reach the server") { server.asked.contains("/slow") && view.isLoading }
      tab.stopLoading()
      try await Self.until("WebKit to end the load") { !view.isLoading }
      #expect(!tab.state.isLoading && tab.lastCommittedURL == page)
    }
  }

  @Test("The tab stops loading at once, WebKit ends the load, and the same address opens again", arguments: [(false, 0), (false, 600), (true, 600)])
  func ends(replacesAnother: Bool, reopensAfter milliseconds: Int) async throws {
    try await Self.browse { server, tab, view, page in
      if replacesAnother { tab.load(page.appending(path: "another")) }
      tab.load(page)
      #expect(tab.state.isLoading)
      tab.stopLoading()
      #expect(!tab.state.isLoading)
      if milliseconds > 0 {
        try await Self.until("WebKit to end the load") { !view.isLoading }
        try await Task.sleep(for: .milliseconds(milliseconds))
        #expect(!view.isLoading && !tab.state.isLoading && tab.lastCommittedURL == nil)
      }

      server.answers = true
      tab.load(page)
      #expect(tab.state.isLoading && tab.state.url == page)
      try await Self.until("the page to open") { tab.lastCommittedURL == page && !tab.state.isLoading }
    }
  }
}
