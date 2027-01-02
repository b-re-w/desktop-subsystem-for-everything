import Foundation
import LicencesCore

/// Where the packages put the lists of the works they are made from.
public enum LicencePlaces {
    /// The folder of DSL's licences, which is the only subsystem with a package for macOS. The app is in the folder
    /// of DSL's programs (`/usr/local/lib/dsl/bin`), and this app has no works of others in it beside those.
    public static func folders(programs: URL) -> [LicenceFolder] {
        [LicenceFolder(programs.appendingPathComponent("../../../share/doc/dsl").standardizedFileURL)]
    }
}
