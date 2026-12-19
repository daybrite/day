// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

import SwiftUI

private struct Frames: PreferenceKey {
    static let defaultValue: [String: CGRect] = [:]
    static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
        value.merge(nextValue()) { _, new in new }
    }
}

private extension View {
    func record(_ key: String) -> some View {
        background(GeometryReader { geometry in
            Color.clear.preference(key: Frames.self, value: [key: geometry.frame(in: .global)])
        })
    }
}

@main
struct Reference: App {
    var body: some Scene {
        WindowGroup {
            // Synthetic text and dimensions shared with layout_metrics.rs.
            VStack(alignment: .leading) {
                Text(verbatim: "Ag").record("first")
                Text(verbatim: "Ag").record("second")
                HStack(alignment: .firstTextBaseline) {
                    Text(verbatim: "Ag").record("lead")
                    Text(verbatim: "Ag").font(.caption).record("caption")
                }
                Text(verbatim: "Open the next message in the inbox")
                    .fixedSize(horizontal: false, vertical: true).frame(width: 216).record("wrap")
                Text(verbatim: "Ag").frame(maxWidth: .infinity).record("span")
            }
            .font(.body)
            .onPreferenceChange(Frames.self) { frames in
                guard let a = frames["first"], let b = frames["second"],
                      let lead = frames["lead"], let caption = frames["caption"],
                      let wrap = frames["wrap"], let span = frames["span"] else { return }
                let metrics = [a.height, b.minY - a.maxY, lead.height, caption.minY - lead.minY,
                               wrap.height, span.width]
                #if os(macOS)
                let directory = URL(fileURLWithPath: ProcessInfo.processInfo.environment["TMPDIR"]!)
                #else
                let directory = FileManager.default.temporaryDirectory
                #endif
                let url = directory.appendingPathComponent("reference-layout.json")
                try! JSONEncoder().encode(metrics).write(to: url, options: .atomic)
            }
        }
        #if os(macOS)
        .defaultSize(width: 960, height: 640)
        #endif
    }
}
