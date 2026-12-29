import XCTest

final class PlanAlertTests: XCTestCase {
    func testOnlyFreshRemotePlanActionsMayCarryConsent() {
        let now = Date(timeIntervalSince1970: 1_000)
        func response(_ action: String, category: String = "HASTE_PLAN", remote: Bool = true,
                      age: TimeInterval = 1) -> PlanAnswer? {
            PlanAnswer.notification(action: action, category: category, remote: remote,
                                    delivered: now.addingTimeInterval(-age), now: now)
        }
        XCTAssertEqual(response("HASTE_PLAN_ACCEPT"), .accept)
        XCTAssertEqual(response("HASTE_PLAN_DECLINE"), .decline)
        XCTAssertNil(response("HASTE_REVIEW"))
        XCTAssertNil(response("HASTE_PLAN_ACCEPT", category: "HASTE_QUESTION"))
        XCTAssertNil(response("HASTE_PLAN_ACCEPT", category: "HASTE_MAC"))
        XCTAssertNil(response("HASTE_PLAN_ACCEPT", remote: false))
        XCTAssertNil(response("HASTE_PLAN_ACCEPT", age: 300))
        XCTAssertNil(response("HASTE_PLAN_DECLINE", age: -1))
    }

    func testLiveButtonsRequireAnExactPlanAndAReviewLocator() {
        let key = String(repeating: "af", count: 32)
        var state = HasteActivityAttributes.ContentState(phase: .approval, reference: key, plan: true)
        XCTAssertEqual(state.planReference, key)
        state.plan = false
        XCTAssertNil(state.planReference)
        XCTAssertNotNil(state.reviewURL)
        XCTAssertNil(HasteActivityAttributes.ContentState(phase: .running, reference: key, plan: true).planReference)
        func tracked(_ phase: WorkLiveAttributes.ContentState.Phase, key: String, plan: Bool?) -> String? {
            WorkLiveAttributes.ContentState(phase: phase, reference: key, steps: 0, workers: 0,
                                            passed: nil, failed: nil, plan: plan).planReference
        }
        XCTAssertEqual(tracked(.waiting, key: key, plan: true), key)
        XCTAssertNil(tracked(.waiting, key: key.uppercased(), plan: true))
        XCTAssertNil(tracked(.waiting, key: key, plan: nil))
        XCTAssertNil(tracked(.working, key: key, plan: true))
        XCTAssertNil(tracked(.finished, key: key, plan: true))
        XCTAssertNil(tracked(.unavailable, key: key, plan: true))
    }

    func testAnActionCannotAnswerAnotherTurnANativePromptOrAnArbitraryChoice() {
        let choices = ["No, cancel", "Yes, run plan"]
        func feed(source: String = "Haste", detail: String = "Plan: Restore panes", options: [String]) -> WorkFeed {
            let item = WorkItem(id: "haste:task", revision: "plan", title: "Layout", source: source, harness: source,
                                model: nil, project: nil, state: "waiting", detail: detail, updated_ms: 0, workers: [],
                                action: "answer", choices: options)
            return WorkFeed(machine: "mac", items: [item], sources: [source], unavailable: [])
        }
        var current = feed(options: choices)
        let ref = current.items[0].ref(on: current.machine)
        XCTAssertEqual(PlanAnswer.accept.choice(ref, in: current), "Yes, run plan")
        XCTAssertEqual(PlanAnswer.decline.choice(ref, in: current), "No, cancel")
        current.items[0].revision = "other"
        XCTAssertNil(PlanAnswer.accept.choice(ref, in: current))
        current.items[0].revision = ref.revision
        current.items[0].action = nil
        XCTAssertNil(PlanAnswer.accept.choice(ref, in: current))
        XCTAssertNil(PlanAnswer.accept.choice(ref, in: feed(options: ["First", "Second"])))
        XCTAssertNil(PlanAnswer.accept.choice(ref, in: feed(detail: "Review on Mac", options: ["Deny", "Approve"])))
        XCTAssertNil(PlanAnswer.decline.choice(ref, in: feed(source: "OMP", options: choices)))
        XCTAssertNil(PlanAnswer.decline.choice(ref, in: feed(options: ["Yes, run plan", "No, cancel"])))
    }
}
