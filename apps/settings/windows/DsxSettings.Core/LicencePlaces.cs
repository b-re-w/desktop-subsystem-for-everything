using System.IO;
using Dsx.Settings.Licences;

namespace Dsx.Settings.Core;

/// <summary>Where the packages put the lists of the works they are made from.</summary>
public static class LicencePlaces
{
    /// <summary>The folder of each installed subsystem's licences, and this app's own. The app is in a folder of its
    /// own in DSL's, and the other subsystems are beside that. Which of them a work is in is only said when there
    /// is more than one.</summary>
    public static IReadOnlyList<LicenceFolder> Folders(string appFolder)
    {
        var subsystems = new[] { new LicenceFolder(Path.GetFullPath(Path.Combine(appFolder, "..", "licenses")), "DSL") }
            .Concat(KernelKind.All.Select(kind => new LicenceFolder(
                Path.Combine(Path.GetDirectoryName(kind.Locate(appFolder))!, "licenses"), kind.Folder)))
            .ToList();
        if (subsystems.Count(folder => LicenceList.IsIn(folder.Path)) < 2)
        {
            subsystems = subsystems.Select(folder => folder with { Product = "" }).ToList();
        }
        return subsystems.Append(new LicenceFolder(appFolder)).ToList();
    }
}
