import SwiftUI

@main
struct StenoPhoneTestApp: App {
    @State private var recorder = Recorder()

    var body: some Scene {
        WindowGroup { CallView(recorder: recorder) }
    }
}
