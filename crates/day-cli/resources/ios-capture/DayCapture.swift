// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

import Foundation
import XCTest

final class DayCapture: XCTestCase {
    // The host drives the app. This runner only reads the main display, including
    // SpringBoard-owned chrome and permission dialogs.
    @MainActor
    func testCaptureSession() throws {
        let env = ProcessInfo.processInfo.environment
        let session = try XCTUnwrap(env["DAY_CAPTURE_ID"])
        let orientations: [String: UIDeviceOrientation] = [
            "portrait": .portrait, "portraitUpsideDown": .portraitUpsideDown,
            "landscapeLeft": .landscapeLeft, "landscapeRight": .landscapeRight
        ]
        if let orientation = orientations[env["DAY_CAPTURE_ORIENTATION"] ?? ""],
           XCUIDevice.shared.orientation != orientation {
            XCUIDevice.shared.orientation = orientation
        }

        let files = FileManager.default
        let dir = files.temporaryDirectory.appendingPathComponent(session, isDirectory: true)
        try files.createDirectory(at: dir, withIntermediateDirectories: false)
        defer { try? files.removeItem(at: dir) }
        let heartbeat = dir.appendingPathComponent("heartbeat")
        try Data().write(to: heartbeat)
        try Data().write(to: dir.appendingPathComponent("ready"))
        var checkHeartbeat = Date()
        while !files.fileExists(atPath: dir.appendingPathComponent("stop").path) {
            if checkHeartbeat <= Date() {
                let attributes = try files.attributesOfItem(atPath: heartbeat.path)
                guard let date = attributes[.modificationDate] as? Date, date.timeIntervalSinceNow > -90 else { return }
                checkHeartbeat = Date().addingTimeInterval(5)
            }
            let requests = try files.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
            for request in requests where request.lastPathComponent.hasPrefix("request-") {
                let frame = request.appendingPathComponent("frame.png")
                if !files.fileExists(atPath: frame.path) {
                    // The host may abandon a request after a timeout.
                    autoreleasepool {
                        _ = try? XCUIScreen.main.screenshot().pngRepresentation.write(to: frame, options: .atomic)
                    }
                }
            }
            RunLoop.current.run(until: Date().addingTimeInterval(0.015))
        }
    }
}
