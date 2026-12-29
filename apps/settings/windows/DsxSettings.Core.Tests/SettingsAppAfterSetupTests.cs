using Dsx.Setup;
using Xunit;

namespace Dsx.Settings.Core.Tests;

public class SettingsAppAfterSetupTests
{
    [Theory]
    [InlineData(true, true, false, false, true, true)]
    // Silent or deployed, a repair or a removal, an update, a restart to come, and nobody at a desktop.
    [InlineData(false, true, false, false, true, false)]
    [InlineData(true, false, false, false, true, false)]
    [InlineData(true, true, true, false, true, false)]
    [InlineData(true, true, false, true, true, false)]
    [InlineData(true, true, false, false, false, false)]
    public void x_fr20_the_app_opens_after_a_persons_first_installation_alone(
        bool full, bool installed, bool updated, bool restarts, bool person, bool opens) =>
        Assert.Equal(opens, SettingsApp.Opens(full, installed, updated, restarts, person));
}
