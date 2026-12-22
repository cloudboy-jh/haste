import XCTest

final class PhoneRequestTests: XCTestCase {
    private let field = UUID()
    private let voice = PhoneRequest.Source.voice(dictation: true)

    func testOnlySpeechWithDictationAccessDefaultsToTheCapturedField() {
        for input in ["Dictation test", "Open Spotify", "What’s playing?", "Please dictate hello",
                      "Dictated text", "Dictate-now", "Hasten", "Haste-now", "Haste", "Haste: ...",
                      "Hey Haste, open Spotify", "Say Haste, open Spotify"] {
            let spoken = PhoneRequest(input, source: voice, captured: field)
            XCTAssertEqual(spoken.target(preparation: .ready(field)), .dictation(field), input)
            XCTAssertEqual(spoken.text, input[...])
            XCTAssertEqual(spoken.target(preparation: .noField(field, "No text field")), .command, input)
            for source in [PhoneRequest.Source.typed, .voice(dictation: false)] {
                let request = PhoneRequest(input, source: source)
                XCTAssertEqual(request.target(preparation: .ready(field)), .command, input)
                XCTAssertEqual(request.target(preparation: nil), .command, input)
                XCTAssertEqual(request.text, input[...])
            }
        }
    }

    func testHasteAddressesACommandEvenWhenFieldCheckFails() {
        let payload = "Open  Spotify, then say ‘Hi!’"
        for separator in [" ", "\t", ",", ".", ":", ";", "!", "?", " : ,  "] {
            for source in [voice, .typed, .voice(dictation: false)] {
                let request = PhoneRequest("  hAsTe\(separator)\(payload)  ", source: source, captured: field)
                XCTAssertEqual(request.target(preparation: .ready(field)), .command)
                XCTAssertEqual(request.target(preparation: .failed(field, "Protected")), .command)
                XCTAssertEqual(request.target(preparation: nil), .command)
                XCTAssertEqual(request.text, payload[...])
            }
        }
    }

    func testAddressCanIntroduceDictationButNotEscapeItsPayload() {
        for source in [voice, .typed] {
            let request = PhoneRequest("Haste, dIcTaTe: Haste, open Spotify", source: source, captured: field)
            XCTAssertEqual(request.target(preparation: .ready(field)), .dictation(field))
            XCTAssertEqual(request.text, "Haste, open Spotify")
            XCTAssertNil(request.target(preparation: .noField(field, "No field")))
            XCTAssertNil(request.edited("Haste, dictate!").target(preparation: .ready(field)))
        }
    }

    func testShortcutsAreAlreadyCommands() {
        for input in ["Dictate: hello", "Haste, open Spotify"] {
            let shortcut = PhoneRequest(input, source: .shortcut)
            XCTAssertEqual(shortcut.target(preparation: .ready(field)), .command)
            XCTAssertEqual(shortcut.text, input[...])
        }
    }

    func testOnlyTheFirstPrefixAndItsSeparatorsAreStripped() {
        for payload in ["Dictate Open  Spotify, then say ‘Hi!’", "Haste, open Spotify"] {
            for separator in [" ", "\t", ",", ".", ":", ";", "!", "?", " : ,  "] {
                for source in [voice, .typed] {
                    let request = PhoneRequest("  dIcTaTe\(separator)\(payload)  ", source: source, captured: field)
                    XCTAssertEqual(request.target(preparation: .ready(field)), .dictation(field), separator)
                    XCTAssertNil(request.target(preparation: .noField(field, "No text field")))
                    XCTAssertEqual(request.text, payload[...])
                }
            }
        }
    }

    func testDictationCannotBecomeACommandOrUseAnotherCapture() {
        for input in ["Open Spotify", "Dictate: Open Spotify"] {
            let request = PhoneRequest(input, source: voice, captured: field)
            XCTAssertNil(request.target(preparation: nil))
            XCTAssertNil(request.target(preparation: .waiting(field)))
            XCTAssertNil(request.target(preparation: .failed(field, "Protected")))
            XCTAssertNil(request.target(preparation: .ready(UUID())))
            XCTAssertNil(request.target(preparation: .noField(UUID(), "No text field")))
            let missing = PhoneRequest(input, source: voice)
            XCTAssertNil(missing.target(preparation: .ready(field)))
            XCTAssertNil(missing.target(preparation: .noField(field, "No text field")))
        }
        XCTAssertNil(PhoneRequest("Dictate hello", source: .voice(dictation: false)).target(preparation: nil))
    }

    func testOnlyAnExplicitNoFieldReplyCanReleaseSpeechAsACommand() {
        let request = PhoneRequest("Open Spotify", source: voice, captured: field)
        XCTAssertEqual(request.target(preparation: FieldPreparation(prepared: field, message: nil, noField: nil)), .dictation(field))
        XCTAssertEqual(request.target(preparation: FieldPreparation(prepared: field, message: "No field", noField: true)), .command)
        for flag in [nil, false] as [Bool?] {
            XCTAssertNil(request.target(preparation: FieldPreparation(prepared: field, message: "No field", noField: flag)))
        }
        for message in [nil, ""] as [String?] {
            XCTAssertNil(request.target(preparation: FieldPreparation(prepared: field, message: message, noField: true)))
        }
    }

    func testReviewEditsPreserveCaptureEvenThroughAnExplicitCommand() {
        let request = PhoneRequest("Open Spotify", source: voice, captured: field)
        let addressed = request.edited("Haste, open Spotify")
        XCTAssertEqual(addressed.target(preparation: .failed(field, "Expired")), .command)
        let revised = addressed.edited("What’s playing?")
        XCTAssertEqual(revised.target(preparation: .ready(field)), .dictation(field))
        XCTAssertNil(revised.target(preparation: nil))
        XCTAssertNil(revised.target(preparation: .noField(UUID(), "No field")))
        XCTAssertNil(revised.edited("Dictate hello").target(preparation: .ready(UUID())))
        XCTAssertNil(revised.edited("Dictate hello").target(preparation: .noField(field, "No field")))
    }

    func testBareDictateNeedsWordsEvenWhenAFieldIsReady() {
        for input in ["Dictate", " dictate!  ", "DICTATE: , ..."] {
            let request = PhoneRequest(input, source: voice, captured: field)
            XCTAssertEqual(request.intent, .dictation)
            XCTAssertNil(request.target(preparation: .ready(field)))
            XCTAssertNil(request.target(preparation: .noField(field, "No field")))
        }
        XCTAssertNil(PhoneRequest(" \n").target(preparation: .ready(field)))
    }
}
