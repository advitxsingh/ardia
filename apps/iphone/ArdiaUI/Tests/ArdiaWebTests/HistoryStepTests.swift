import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct HistoryStepTests {
  struct Case: Sendable {
    var isHistory = true
    var redirect = "https://b.test/"
    var method = "GET"
    var isStopped = false
    var isLost = true
    var reopens = true
  }

  @Test(arguments: [
    Case(),
    Case(isHistory: false, isLost: false, reopens: false),
    Case(redirect: "https://a.test/item", isLost: false, reopens: false),
    Case(method: "POST", reopens: false),
    Case(isStopped: true, reopens: false),
  ])
  func `only a history step back at its own address after a redirect is lost, and it reopens once`(_ test: Case) throws {
    let item = try #require(URL(string: "https://a.test/item"))
    let redirect = try #require(URL(string: test.redirect))
    var step = HistoryStep()
    step.allowed(URLRequest(url: item), isHistory: test.isHistory)
    step.started()
    let early = step.returned(to: item)
    #expect(!early)
    var request = URLRequest(url: redirect)
    request.httpMethod = test.method
    step.allowed(request, isHistory: test.isHistory)
    if test.isStopped { step.stop() }
    let lost = step.returned(to: item)
    #expect(lost == test.isLost)
    #expect(step.isLost == test.isLost)
    #expect(step.redirect == (test.reopens ? redirect : nil))
    step.reopened()
    #expect(step.isLost == test.isLost && step.redirect == nil)
    step.ended()
    #expect(!step.isLost)
    let again = step.returned(to: item)
    #expect(!again)
  }
}
