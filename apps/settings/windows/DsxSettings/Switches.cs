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
    internal static void Start(ButtonBase owner, Action click)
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

/// <summary>A card that opens a page, with its name and its press for a screen reader. WPF UI's
/// own card has neither: UI Automation shows the texts on it and nothing to press.</summary>
public class PageCard : CardAction
{
    public PageCard() => SetResourceReference(StyleProperty, typeof(CardAction));

    protected override AutomationPeer OnCreateAutomationPeer() => new PageCardAutomationPeer(this, OnClick);
}

public sealed class PageCardAutomationPeer : ButtonBaseAutomationPeer, IInvokeProvider
{
    private readonly Action _click;

    public PageCardAutomationPeer(PageCard owner, Action click) : base(owner) => _click = click;

    protected override string GetClassNameCore() => nameof(PageCard);

    protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.Button;

    public override object? GetPattern(PatternInterface pattern) =>
        pattern == PatternInterface.Invoke ? this : base.GetPattern(pattern);

    void IInvokeProvider.Invoke() => AutomationPress.Start((ButtonBase)Owner, _click);
}

public sealed class SettingSwitchAutomationPeer : ToggleButtonAutomationPeer, IToggleProvider
{
    private readonly Action _click;

    public SettingSwitchAutomationPeer(SettingSwitch owner, Action click) : base(owner) => _click = click;

    void IToggleProvider.Toggle() => AutomationPress.Start((ToggleButton)Owner, _click);

    ToggleState IToggleProvider.ToggleState => AutomationPress.State((ToggleButton)Owner);
}
