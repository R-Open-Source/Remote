import Foundation

/// Test-only helper for tests/links.py. Decode a short-lived fixture into
/// the private pipe opened by the test, never the runner's logs.
@main
enum ReadLink {
    static func main() {
        guard isatty(STDOUT_FILENO) == 0,
              CommandLine.arguments.count == 2,
              let link = LinkImage.read(URL(fileURLWithPath: CommandLine.arguments[1]))
        else { exit(1) }
        FileHandle.standardOutput.write(Data(link.utf8))
    }
}
