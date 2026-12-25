using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls.Primitives;
using System.Windows.Threading;
using Wpf.Ui.Controls;

namespace Dsx.Settings;

// The pages act on a switch's Click. WPF's own switch raises none when UI Automation turns
// them: the switch moves and nothing is saved. A screen reader, voice access and the like all
// turn a switch that way. The one below presses the control instead, as the mouse and the
// keyboard do. It looks the same as the one it replaces: it keeps that one's style.

/// <summary>A switch that does the same for a screen reader as for the mouse.</summary>
public class SettingSwitch : ToggleSwitch
{
    public SettingSwitch() => SetResourceReference(StyleProperty, typeof(ToggleSwitch));

    protected override AutomationPeer OnCreateAutomationPeer() => new SettingSwitchAutomationPeer(this, OnClick);
}

/// <summary>A press asked for through UI Automation. It runs after the call returns, as WPF's
/// own button does: what a press does may show a window that waits for the user.</summary>
internal static class AutomationPress
{
    internal static void Start(ToggleButton owner, Action click)
    {
        if (!owner.IsEnabled)
        {
            throw new ElementNotEnabledException();
        }
        owner.Dispatcher.BeginInvoke(DispatcherPriority.Input, () =>
        {
            if (owner.IsEnabled)
            {
                click();
            }
        });
    }

    internal static ToggleState State(ToggleButton owner) => owner.IsChecked switch
    {
        true => ToggleState.On,
        false => ToggleState.Off,
        null => ToggleState.Indeterminate,
    };
}

public sealed class SettingSwitchAutomationPeer : ToggleButtonAutomationPeer, IToggleProvider
{
    private readonly Action _click;

    public SettingSwitchAutomationPeer(SettingSwitch owner, Action click) : base(owner) => _click = click;

    void IToggleProvider.Toggle() => AutomationPress.Start((ToggleButton)Owner, _click);

    ToggleState IToggleProvider.ToggleState => AutomationPress.State((ToggleButton)Owner);
}
