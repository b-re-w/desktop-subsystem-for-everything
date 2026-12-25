using System.ComponentModel;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using Dsx.Settings.Core;
using Microsoft.Win32;
using Wpf.Ui.Appearance;
using Wpf.Ui.Controls;

namespace Dsx.Settings;

/// <summary>The app's one window: the installed systems, and the page of the one that is open.</summary>
public partial class MainWindow : FluentWindow
{
    private readonly SettingsModel _model;
    private double _pageSide;

    public MainWindow(SettingsModel model)
    {
        _model = model;
        DataContext = model;
        InitializeComponent();
        // Width and Height are the size it prefers; on a screen too small for that it opens
        // smaller, inside the work area, so its title bar can be grabbed.
        StartupPlacement.Attach(this);
        // The title bar dims while another window has the focus, as Windows' own do.
        TitleBarActivation.Attach(this);
        // The light or the dark theme Windows uses for apps, its accent colour, and their changes
        // while the app runs.
        SystemThemeWatcher.Watch(this, WindowBackdropType.Mica, true);
        SizeChanged += (_, e) => ApplyPageMargins(e.NewSize.Width);
        Loaded += (_, _) =>
        {
            // The watcher follows changes; the theme to start with is the apps' setting, which it
            // does not read itself.
            ApplicationThemeManager.Apply(AppsUseDarkTheme() ? ApplicationTheme.Dark : ApplicationTheme.Light,
                WindowBackdropType.Mica, true);
            NameTitleBarButtons();
            _model.Follow();
        };
        // A subsystem's program that ended, as an update ends it, is started again when the user
        // comes back to the window.
        Activated += (_, _) =>
        {
            if (IsLoaded)
            {
                _model.Follow();
            }
        };
        StateChanged += (_, _) =>
        {
            if (WindowState == WindowState.Minimized)
            {
                _model.Rest();
            }
            else
            {
                _model.Follow();
            }
        };
        Closed += (_, _) => _model.Rest();
        KeyDown += OnKey;
    }

    internal void Open(InstanceRow instance)
    {
        _model.Show(instance);
        Scroller.ScrollToTop();
        // The entry that had the focus is gone from the screen.
        Dispatcher.BeginInvoke(() => BackButton.Focus(), DispatcherPriority.Input);
    }

    private void OnBack(object sender, RoutedEventArgs e) => _model.Back();

    /// <summary>Alt and the left arrow, or the keyboard's own Back key, goes back to the list.</summary>
    private void OnKey(object sender, KeyEventArgs e)
    {
        if (_model.IsInstance && (e.Key == Key.BrowserBack
                || (e.Key == Key.System && e.SystemKey == Key.Left && Keyboard.Modifiers == ModifierKeys.Alt)))
        {
            _model.Back();
            e.Handled = true;
        }
    }

    /// <summary>Pages sit 56 px from the edges in a wide window and 36 px in a narrow one, as the
    /// Windows Settings app's do; 1008 px is WinUI's wide breakpoint. The margins are set only when
    /// the window crosses it, not on every step of a resize.</summary>
    private void ApplyPageMargins(double width)
    {
        var side = width >= 1008 ? 56 : 36;
        if (side == _pageSide)
        {
            return;
        }
        _pageSide = side;
        Application.Current.Resources["PageHeaderMargin"] = new Thickness(side, 16, side, 20);
        Application.Current.Resources["PageContentMargin"] = new Thickness(side, 0, side, 24);
    }

    /// <summary>Names the title bar's buttons for screen readers: the library draws each as a
    /// glyph with no name. The maximize button says "Restore" while the window is maximized, as
    /// Windows' own does.</summary>
    private void NameTitleBarButtons()
    {
        var buttons = Descendants<TitleBarButton>(this).ToList();
        void NameAll()
        {
            foreach (var button in buttons)
            {
                var key = button.ButtonType switch
                {
                    TitleBarButtonType.Minimize => "Minimize",
                    TitleBarButtonType.Maximize or TitleBarButtonType.Restore =>
                        WindowState == WindowState.Maximized ? "Restore" : "Maximize",
                    TitleBarButtonType.Close => "Close",
                    _ => null,
                };
                if (key is not null)
                {
                    AutomationProperties.SetName(button, App.Text.Get(key));
                }
            }
        }
        NameAll();
        StateChanged += (_, _) => NameAll();
        var type = DependencyPropertyDescriptor.FromProperty(TitleBarButton.ButtonTypeProperty, typeof(TitleBarButton));
        foreach (var button in buttons)
        {
            type.AddValueChanged(button, (_, _) => NameAll());
        }
    }

    private static IEnumerable<T> Descendants<T>(DependencyObject root) where T : DependencyObject
    {
        for (var i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            if (child is T found)
            {
                yield return found;
            }
            foreach (var deeper in Descendants<T>(child))
            {
                yield return deeper;
            }
        }
    }

    /// <summary>Whether Windows has apps use the dark theme.</summary>
    private static bool AppsUseDarkTheme()
    {
        using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        return key?.GetValue("AppsUseLightTheme") is int light && light == 0;
    }
}
