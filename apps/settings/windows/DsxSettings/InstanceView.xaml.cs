using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using Dsx.Settings.Core;

namespace Dsx.Settings;

/// <summary>The page of one system.</summary>
public partial class InstanceView : UserControl
{
    public InstanceView() => InitializeComponent();

    private static T? RowOf<T>(object sender) where T : class => (sender as FrameworkElement)?.DataContext as T;

    private async void OnMadeDefault(object sender, RoutedEventArgs e)
    {
        if (RowOf<InstanceRow>(sender) is { } instance)
        {
            await instance.MakeDefaultAsync();
        }
    }

    private async void OnOptionSwitched(object sender, RoutedEventArgs e)
    {
        if (RowOf<OptionRow>(sender) is { } option)
        {
            await option.SetOnAsync(((SettingSwitch)sender).IsChecked == true);
        }
    }

    private async void OnUserSetUp(object sender, RoutedEventArgs e)
    {
        if (RowOf<OptionRow>(sender) is { } option)
        {
            await option.SetUpUserAsync();
        }
    }

    private async void OnOptionLeft(object sender, KeyboardFocusChangedEventArgs e)
    {
        if (RowOf<OptionRow>(sender) is { } option)
        {
            await option.SetTextAsync(((TextBox)sender).Text);
        }
    }

    private async void OnOptionKey(object sender, KeyEventArgs e)
    {
        if (RowOf<OptionRow>(sender) is not { } option)
        {
            return;
        }
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            await option.SetTextAsync(((TextBox)sender).Text);
        }
        else if (e.Key == Key.Escape)
        {
            // What was typed is given up.
            e.Handled = true;
            ((TextBox)sender).Text = option.Text;
        }
    }

    private async void OnPortSwitched(object sender, RoutedEventArgs e)
    {
        if (RowOf<PortRow>(sender) is { } port)
        {
            await port.SetOpenAsync(((SettingSwitch)sender).IsChecked == true);
        }
    }

    private async void OnHostPortLeft(object sender, KeyboardFocusChangedEventArgs e)
    {
        if (RowOf<PortRow>(sender) is { } port)
        {
            await port.SetHostPortAsync(((TextBox)sender).Text);
        }
    }

    private async void OnHostPortKey(object sender, KeyEventArgs e)
    {
        if (RowOf<PortRow>(sender) is not { } port)
        {
            return;
        }
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            await port.SetHostPortAsync(((TextBox)sender).Text);
        }
        else if (e.Key == Key.Escape)
        {
            // What was typed is given up.
            e.Handled = true;
            ((TextBox)sender).Text = port.HostPort;
        }
    }

    private async void OnShareSwitched(object sender, RoutedEventArgs e)
    {
        if (RowOf<ShareRow>(sender) is { } share)
        {
            await share.SetAsync(((SettingSwitch)sender).IsChecked == true);
        }
    }

    private async void OnFolderRemoved(object sender, RoutedEventArgs e)
    {
        if (RowOf<FolderRow>(sender) is { } folder)
        {
            await folder.RemoveAsync();
        }
    }

    private async void OnDesktopAdded(object sender, RoutedEventArgs e)
    {
        if (RowOf<DesktopRow>(sender) is { } desktop)
        {
            await desktop.AddAsync();
        }
    }

    private async void OnDesktopRemoved(object sender, RoutedEventArgs e)
    {
        if (RowOf<DesktopRow>(sender) is { } desktop)
        {
            await desktop.RemoveAsync();
        }
    }

    private async void OnFeatureAdded(object sender, RoutedEventArgs e)
    {
        if (RowOf<FeatureRow>(sender) is { } feature)
        {
            await feature.AddAsync();
        }
    }

    private async void OnFeatureRemoved(object sender, RoutedEventArgs e)
    {
        if (RowOf<FeatureRow>(sender) is { } feature)
        {
            await feature.RemoveAsync();
        }
    }

    private async void OnOfflineSwitched(object sender, RoutedEventArgs e)
    {
        if (RowOf<FeatureList>(sender) is { } features)
        {
            await features.SetOfflineAsync(((SettingSwitch)sender).IsChecked == true);
        }
    }

    private async void OnUnchosenRemoved(object sender, RoutedEventArgs e)
    {
        if (RowOf<FeatureList>(sender) is { } features)
        {
            await features.RemoveUnchosenAsync();
        }
    }

    private void OnMoreFeatures(object sender, RoutedEventArgs e) => RowOf<FeatureList>(sender)?.ShowMore();

    private async void OnFolderAdded(object sender, RoutedEventArgs e)
    {
        if (DataContext is InstanceRow instance && Window.GetWindow(this) is { } window
            && FolderPicker.Pick(window) is { } folder)
        {
            await instance.AddFolderAsync(folder);
        }
    }
}
