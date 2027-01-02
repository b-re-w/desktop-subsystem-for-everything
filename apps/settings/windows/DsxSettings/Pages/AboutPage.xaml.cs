using System.Windows;
using Dsx.Settings.Core;

namespace Dsx.Settings.Pages;

/// <summary>What the system is, and the versions of what runs it.</summary>
public partial class AboutPage : InstancePage
{
    public AboutPage()
    {
        InitializeComponent();
        AppVersion.Text = Shell.Version;
        Loaded += async (_, _) => KernelVersion.Text = await Instance.AskKernelAsync();
    }

    private void OnLicences(object sender, RoutedEventArgs e) => LicencesCard.Open(Root, LicencePlaces.Folders(AppContext.BaseDirectory),
        closed: () => WorkingSetTrim.PageLeft(Window.GetWindow(this)!));
}
