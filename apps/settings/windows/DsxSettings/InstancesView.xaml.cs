using System.Windows;
using System.Windows.Controls;
using Dsx.Settings.Core;

namespace Dsx.Settings;

/// <summary>The list of the installed systems.</summary>
public partial class InstancesView : UserControl
{
    public InstancesView() => InitializeComponent();

    private void OnOpen(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: InstanceRow instance }
            && Window.GetWindow(this) is MainWindow window)
        {
            window.Open(instance);
        }
    }
}
