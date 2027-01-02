using System.IO;
using Dsx.Settings.Licences;
using Xunit;

namespace Dsx.Settings.Core.Tests;

public sealed class LicencePlacesTests : IDisposable
{
    private readonly string _root = Path.Combine(Path.GetTempPath(), Path.GetRandomFileName());

    public void Dispose() => Directory.Delete(_root, true);

    private void Install(params string[] folders)
    {
        foreach (var folder in folders)
        {
            Directory.CreateDirectory(Path.Combine(_root, folder));
            File.WriteAllText(Path.Combine(_root, folder, LicenceList.FileName), "{\"works\":[]}");
        }
    }

    [Fact]
    public void x_nfr6_the_lists_of_every_installed_subsystem_are_read()
    {
        Install("DSL/licenses", "DSL/settings", "DSG/licenses");
        var app = Path.Combine(_root, "DSL", "settings");
        var read = LicencePlaces.Folders(app).Where(folder => LicenceList.IsIn(folder.Path)).ToList();
        Assert.Equal(new[] { "DSL", "DSG", "" }, read.Select(folder => folder.Product));
    }

    [Fact]
    public void x_nfr6_a_product_is_only_named_beside_another()
    {
        Install("DSL/licenses", "DSL/settings");
        Assert.All(LicencePlaces.Folders(Path.Combine(_root, "DSL", "settings")), folder => Assert.Equal("", folder.Product));
    }
}
