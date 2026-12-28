// Wrap Sparkle's base64 private seed for Git, or unwrap it in the signing job.
// Input and output paths only. Never print the seed or the wrapping key.
import CryptoKit
import Foundation

enum KeyError: Error { case usage, malformed, mismatch }

func readBase64(_ path: String) throws -> Data {
    let text = try String(contentsOfFile: path, encoding: .utf8)
    guard let bytes = Data(base64Encoded: text.trimmingCharacters(in: .whitespacesAndNewlines)),
          bytes.count == 32 else { throw KeyError.malformed }
    return bytes
}

func run() throws {
    let args = CommandLine.arguments
    guard args.count == 6 else { throw KeyError.usage }
    let key = SymmetricKey(data: try readBase64(args[2]))
    let expected = try readBase64(args[3])
    let seed: Data
    let output: Data
    switch args[1] {
    case "seal":
        seed = try readBase64(args[4])
        guard let sealed = try AES.GCM.seal(seed, using: key).combined else { throw KeyError.malformed }
        output = sealed
    case "open":
        let sealed = try Data(contentsOf: URL(fileURLWithPath: args[4]))
        seed = try AES.GCM.open(AES.GCM.SealedBox(combined: sealed), using: key)
        output = seed.base64EncodedData()
    default:
        throw KeyError.usage
    }
    let signingKey = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
    guard signingKey.publicKey.rawRepresentation == expected else { throw KeyError.mismatch }
    umask(0o077)
    try output.write(to: URL(fileURLWithPath: args[5]), options: .withoutOverwriting)
}

do {
    try run()
} catch {
    fputs("Sparkle key operation failed. Check the unlock file, key pair and output path.\n", stderr)
    exit(1)
}
