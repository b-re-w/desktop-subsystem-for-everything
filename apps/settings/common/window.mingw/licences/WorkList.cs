using System.Windows;
using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Threading;

namespace Dsx.Settings.Licences;

/// <summary>The list of works. Only the rows in sight have controls, however many works there are. The arrow keys go
/// from one to the next, and Enter, Space or a click opens one. Its headings and sentences are read and not
/// stopped at.</summary>
public sealed class WorkList : ListBox
{
    /// <summary>A work was opened.</summary>
    public event Action<Work>? Opened;

    protected override DependencyObject GetContainerForItemOverride() => new WorkListItem();

    protected override bool IsItemItsOwnContainerOverride(object item) => item is WorkListItem;

    protected override void PrepareContainerForItemOverride(DependencyObject element, object item)
    {
        base.PrepareContainerForItemOverride(element, item);
        // A container is used again for another row.
        var row = (WorkListItem)element;
        row.IsWork = item is WorkRow;
        row.Focusable = row.IsWork;
        AutomationProperties.SetName(row, ((LicenceRow)item).Spoken);
    }

    internal void Open(object? item)
    {
        if (item is WorkRow row)
        {
            Opened?.Invoke(row.Work);
        }
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        if (e.Key is Key.Enter or Key.Space && Keyboard.FocusedElement is WorkListItem row)
        {
            Open(ItemContainerGenerator.ItemFromContainer(row));
            e.Handled = true;
            return;
        }
        base.OnKeyDown(e);
    }

    protected override AutomationPeer OnCreateAutomationPeer() => new WorkListAutomationPeer(this);
}

/// <summary>Draws a row with the template that has the name of its kind. The kinds are in the app's library without
/// WPF, which has another name in each app, so the templates cannot name them as types.</summary>
public sealed class RowTemplates : DataTemplateSelector
{
    public static readonly RowTemplates ByKind = new();

    public override DataTemplate? SelectTemplate(object? item, DependencyObject container) =>
        item is null ? null : (container as FrameworkElement)?.TryFindResource(item.GetType().Name) as DataTemplate;
}

/// <summary>A row of the list.</summary>
public sealed class WorkListItem : ListBoxItem
{
    public static readonly DependencyProperty IsWorkProperty = DependencyProperty.Register(
        nameof(IsWork), typeof(bool), typeof(WorkListItem), new PropertyMetadata(false));

    private bool _pressed;

    /// <summary>Whether it is a work, which opens, and not a heading or a sentence.</summary>
    public bool IsWork
    {
        get => (bool)GetValue(IsWorkProperty);
        set => SetValue(IsWorkProperty, value);
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        _pressed = IsWork;
        if (IsWork)
        {
            base.OnMouseLeftButtonDown(e);
        }
    }

    protected override void OnMouseLeave(MouseEventArgs e)
    {
        _pressed = false;
        base.OnMouseLeave(e);
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        base.OnMouseLeftButtonUp(e);
        if (_pressed && ItemsControl.ItemsControlFromItemContainer(this) is WorkList list)
        {
            _pressed = false;
            list.Open(list.ItemContainerGenerator.ItemFromContainer(this));
            e.Handled = true;
        }
    }
}

/// <summary>A list whose works a screen reader can open.</summary>
public sealed class WorkListAutomationPeer : ListBoxAutomationPeer
{
    public WorkListAutomationPeer(WorkList owner) : base(owner)
    {
    }

    protected override string GetClassNameCore() => nameof(WorkList);

    protected override ItemAutomationPeer CreateItemAutomationPeer(object item) => new WorkAutomationPeer(item, this);
}

public sealed class WorkAutomationPeer : ListBoxItemAutomationPeer, IInvokeProvider
{
    public WorkAutomationPeer(object item, WorkListAutomationPeer list) : base(item, list)
    {
    }

    // A row that is out of sight has no control that could say its name.
    protected override string GetNameCore() => ((LicenceRow)Item).Spoken;

    protected override string GetClassNameCore() => nameof(WorkListItem);

    protected override AutomationControlType GetAutomationControlTypeCore() =>
        Item is WorkRow ? AutomationControlType.ListItem : AutomationControlType.Text;

    public override object? GetPattern(PatternInterface pattern) =>
        pattern == PatternInterface.Invoke ? Item is WorkRow ? this : null : base.GetPattern(pattern);

    /// <summary>It opens after the call returned, as a press of a button does.</summary>
    void IInvokeProvider.Invoke()
    {
        var list = (WorkList)ItemsControlAutomationPeer.Owner;
        list.Dispatcher.BeginInvoke(DispatcherPriority.Input, () => list.Open(Item));
    }
}
