using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Threading;
using Wpf.Ui.Controls;
using TextBlock = System.Windows.Controls.TextBlock;
using TextBox = System.Windows.Controls.TextBox;
using Button = Wpf.Ui.Controls.Button;

namespace Dsx.Settings.Licences;

/// <summary>Draws a text with its Korean words kept whole.</summary>
public sealed class Kept : IValueConverter
{
    public static readonly Kept Words = new();

    public object Convert(object? value, Type target, object? parameter, CultureInfo culture) => KoreanWords.Keep(value as string ?? "");

    public object ConvertBack(object value, Type target, object? parameter, CultureInfo culture) => throw new NotSupportedException();
}

/// <summary>The card of a page that opens the licence screen. It has its words from that screen, so a page has nothing
/// but the card and where the lists are.</summary>
public sealed class LicencesCard : SettingCard
{
    private readonly TextBlock _detail;

    public LicencesCard()
    {
        var words = new LicenceWords(UiLanguage.Current.Tag);
        var lines = new StackPanel();
        // The card is in the page before its styles are known, and takes them as they come.
        TextBlock Line(string style)
        {
            var line = new TextBlock();
            line.SetResourceReference(StyleProperty, style);
            lines.Children.Add(line);
            return line;
        }
        Line("CardTitle").Text = KoreanWords.Keep(words["Title"]);
        _detail = Line("CardDescription");
        Content = lines;
        AutomationProperties.SetName(this, words["Title"]);
        Detail = words["Card"];
    }

    /// <summary>The line under the title, which an app may have its own words for.</summary>
    public string Detail
    {
        get => AutomationProperties.GetHelpText(this);
        set
        {
            _detail.Text = KoreanWords.Keep(value);
            AutomationProperties.SetHelpText(this, value);
        }
    }

    /// <summary>Opens the licence screen over the page whose outermost grid is <paramref name="page"/>.</summary>
    public void Open(Grid page, IReadOnlyList<LicenceFolder> folders, Func<string, LicenceFolder?>? more = null, Action? closed = null) =>
        LicencesView.Open(page, this, UiLanguage.Current.Tag, folders, more, closed);
}

/// <summary>The works that the product is made from, whose they are, and their licences in full. It is opened over a
/// page, reads its lists then, and is gone with all it read when the user goes back.</summary>
public partial class LicencesView : UserControl
{
    /// <summary>The page's margins at its sides, which the rows of the list have as their own: the list itself is
    /// as wide as the window, with its scroll bar at the edge.</summary>
    public static readonly DependencyProperty SidesProperty = DependencyProperty.Register(
        nameof(Sides), typeof(Thickness), typeof(LicencesView));

    private static readonly DependencyProperty PageMarginProperty = DependencyProperty.Register(
        "PageMargin", typeof(Thickness), typeof(LicencesView), new PropertyMetadata(default(Thickness), (view, e) =>
        {
            var margin = (Thickness)e.NewValue;
            view.SetValue(SidesProperty, new Thickness(margin.Left, 0, margin.Right, 0));
        }));

    /// <summary>How many of a work's holders its page shows at first. Some have more than a hundred.</summary>
    private const int FirstHolders = 12;

    private readonly LicencesModel _model;
    private readonly Action _left;
    // Where the lists behind the one in sight were scrolled to, and the work that was opened from each.
    private readonly Stack<(double Offset, Work Opened)> _places = new();
    private bool _showing;

    private LicencesView(LicencesModel model, Action left)
    {
        _model = model;
        _left = left;
        InitializeComponent();
        SetResourceReference(PageMarginProperty, "PageContentMargin");
        AutomationProperties.SetName(BackButton, Words["Back"]);
        BackButton.ToolTip = Words["Back"];
        SearchBox.PlaceholderText = Words["Search"];
        AutomationProperties.SetName(SearchBox, Words["Search"]);
        AutomationProperties.SetName(Works, Words["Title"]);
        Show();
    }

    public Thickness Sides => (Thickness)GetValue(SidesProperty);

    private LicenceWords Words => _model.Words;

    /// <summary>Opens the licence screen over the page whose outermost grid is <paramref name="page"/>. When the user
    /// goes back, the page is as it was, and the focus is on <paramref name="opener"/>.</summary>
    /// <param name="closed">is called once the screen and what it read are let go of</param>
    public static void Open(Grid page, UIElement opener, string language, IReadOnlyList<LicenceFolder> folders,
        Func<string, LicenceFolder?>? more = null, Action? closed = null)
    {
        var covered = page.Children.Cast<UIElement>().Where(child => child.Visibility == Visibility.Visible).ToList();
        LicencesView? view = null;
        view = new LicencesView(new LicencesModel(new LicenceWords(language), folders, more), () =>
        {
            page.Children.Remove(view);
            foreach (var child in covered)
            {
                child.Visibility = Visibility.Visible;
            }
            opener.Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => opener.Focus());
            closed?.Invoke();
        });
        foreach (var child in covered)
        {
            child.Visibility = Visibility.Collapsed;
        }
        Grid.SetRowSpan(view, Math.Max(1, page.RowDefinitions.Count));
        Grid.SetColumnSpan(view, Math.Max(1, page.ColumnDefinitions.Count));
        page.Children.Add(view);
        view.Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => view.BackButton.Focus());
    }

    // --- The way through it.

    private void OnOpened(Work work)
    {
        _places.Push((Scroller?.VerticalOffset ?? 0, work));
        _model.Open(work);
        Show();
        BackButton.Focus();
    }

    private void OnParts(Work work)
    {
        _model.OpenParts(work);
        Show();
        Scroller?.ScrollToTop();
        BackButton.Focus();
    }

    private void OnBack(object sender, RoutedEventArgs e) => Back();

    private void Back()
    {
        if (!_model.Back())
        {
            _left();
            return;
        }
        Show();
        if (_model.Shown is WorksPage page && _places.Count > 0)
        {
            var (offset, opened) = _places.Pop();
            var row = page.Rows.FirstOrDefault(one => one is WorkRow { Work: var work } && work == opened);
            // Once the rows are laid out again there is somewhere to scroll to and something to focus.
            Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () =>
            {
                Scroller?.ScrollToVerticalOffset(offset);
                Works.UpdateLayout();
                if (row is not null)
                {
                    Works.ScrollIntoView(row);
                    (Works.ItemContainerGenerator.ContainerFromItem(row) as UIElement)?.Focus();
                }
            });
        }
        else
        {
            BackButton.Focus();
        }
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        // Alt and the left arrow, or the keyboard's own Back key, as in the rest of the app.
        if (e.Key == Key.BrowserBack || (e.Key == Key.System && e.SystemKey == Key.Left && Keyboard.Modifiers == ModifierKeys.Alt))
        {
            Back();
            e.Handled = true;
            return;
        }
        base.OnKeyDown(e);
    }

    private ScrollViewer? Scroller => Works.Template?.FindName("Scroller", Works) as ScrollViewer;

    private void Show()
    {
        _showing = true;
        WorkPanel.Children.Clear();
        var page = _model.Shown as WorksPage;
        Works.Visibility = page is null ? Visibility.Collapsed : Visibility.Visible;
        SearchRow.Visibility = page is null || page.Missing.Length > 0 ? Visibility.Collapsed : Visibility.Visible;
        WorkScroller.Visibility = page is null ? Visibility.Visible : Visibility.Collapsed;
        Title(page?.Title ?? ((Work)_model.Shown).Name);
        if (page is not null)
        {
            SearchBox.Text = page.Search;
            Works.ItemsSource = page.Rows;
            FoundText.Text = page.Found;
        }
        else
        {
            Works.ItemsSource = null;
            WorkScroller.ScrollToTop();
            Fill((Work)_model.Shown);
        }
        _showing = false;
    }

    private void Title(string title)
    {
        Heading.Text = KoreanWords.Keep(title);
        AutomationProperties.SetName(Heading, title);
        AutomationProperties.SetHelpText(BackButton, title);
    }

    private void OnSearch(object sender, TextChangedEventArgs e)
    {
        if (_showing || _model.Shown is not WorksPage page)
        {
            return;
        }
        page.Search = SearchBox.Text;
        Works.ItemsSource = page.Rows;
        Scroller?.ScrollToTop();
        FoundText.Text = page.Found;
        // The focus stays in the box, so a screen reader is told.
        if (page.Found.Length > 0)
        {
            Announce.Say(SearchBox, page.Found);
        }
    }

    // --- A work: the people first, then what it is under, and the texts last.

    private void Fill(Work work)
    {
        var about = string.Join("\n", new[] { work.Purpose, work.About, work.Version }.Where(text => text.Length > 0));
        if (about.Length > 0)
        {
            Add(new TextBlock { Style = Named("PageIntro") }, about);
        }
        AddHolders(work);
        if (work.Licence.Length > 0)
        {
            WorkPanel.Children.Add(new CardControl { Header = Lines(Words["Licence"], Words.Licence(work.Licence)) });
        }
        if (work.Products.Count > 0)
        {
            WorkPanel.Children.Add(new CardControl { Header = Lines(Words.Fill("In", string.Join(", ", work.Products)), "") });
        }
        if (work.Changes.Length > 0)
        {
            AddLink(Words["Changed"], $"{Words["Changes"]}: {work.Changes}", work.Changes, SymbolRegular.BranchFork24);
        }
        if (_model.Parts(work) is not 0)
        {
            var parts = _model.Parts(work) is { } count ? $"{Words["Parts"]} ({count})" : Words["Parts"];
            var card = Card(parts, "", SymbolRegular.Apps24);
            card.Click += (_, _) => OnParts(work);
        }
        if (work.Offer.Length > 0)
        {
            var words = new StackPanel();
            words.Children.Add(new TextBlock { Text = KoreanWords.Keep(Words["Offer"]), Style = Named("CardTitle") });
            // Its words are the notice's own, to be read, selected and copied.
            words.Children.Add(Selectable(work.Offer, "SelectableText", Words["Offer"], 12));
            WorkPanel.Children.Add(new CardControl { Header = words });
        }
        AddLink(Words["Page"], work.Page, work.Page, SymbolRegular.Globe24);
        AddLink(Words["Source"], work.Source, work.Source, SymbolRegular.Code24);
        AddLink(Words["People"], work.People, work.People, SymbolRegular.People24);

        if (work.Texts.Count > 0)
        {
            Add(new TextBlock { Style = Named("SectionHeader") }, Words["Texts"]);
        }
        foreach (var text in work.Texts)
        {
            AddText(text);
        }
    }

    private void AddHolders(Work work)
    {
        var panel = new StackPanel();
        panel.Children.Add(new TextBlock { Text = KoreanWords.Keep(Words["Holders"]), Style = Named("CardDescription") });
        if (work.Holders.Count == 0)
        {
            panel.Children.Add(new TextBlock { Text = KoreanWords.Keep(Words["Nobody"]), Style = Named("CardTitle") });
        }
        else
        {
            var names = Selectable(string.Join("\n", work.Holders.Take(FirstHolders)), "SelectableText", Words["Holders"], 14);
            panel.Children.Add(names);
            if (work.Holders.Count > FirstHolders)
            {
                var all = new Button
                {
                    Content = Words.Fill("All", work.Holders.Count),
                    Margin = new Thickness(0, 8, 0, 0),
                    HorizontalAlignment = HorizontalAlignment.Left,
                };
                all.Click += (_, _) =>
                {
                    names.Text = string.Join("\n", work.Holders);
                    panel.Children.Remove(all);
                    names.IsTabStop = true;
                    names.Focus();
                };
                panel.Children.Add(all);
            }
        }
        WorkPanel.Children.Add(new CardControl { Header = panel });
    }

    private void AddText(WorkText text)
    {
        string words;
        try
        {
            words = text.Read();
        }
        catch (Exception e) when (e is System.IO.IOException or UnauthorizedAccessException or System.IO.InvalidDataException)
        {
            words = e.Message;
        }
        var head = new Grid { Margin = new Thickness(0, 0, 0, 12) };
        head.ColumnDefinitions.Add(new ColumnDefinition());
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        head.Children.Add(new TextBlock { Text = text.Title, Style = Named("CardTitle"), VerticalAlignment = VerticalAlignment.Center });
        var copy = new Button { Content = Words["Copy"], Icon = new SymbolIcon(SymbolRegular.Copy24) };
        AutomationProperties.SetName(copy, $"{Words["Copy"]}, {text.Title}");
        copy.Click += (_, _) =>
        {
            try
            {
                Clipboard.SetDataObject(words, copy: true);
                copy.Content = Words["Copied"];
                Announce.Say(copy, Words["Copied"]);
            }
            catch (ExternalException)
            {
                // Another program holds the clipboard. The text is there to be selected, and the button to be pressed again.
            }
        };
        Grid.SetColumn(copy, 1);
        head.Children.Add(copy);
        var panel = new StackPanel();
        panel.Children.Add(head);
        var box = Selectable(words, "SelectableCode", text.Title, 12);
        box.IsTabStop = true;
        box.IsReadOnlyCaretVisible = true;
        panel.Children.Add(box);
        WorkPanel.Children.Add(new CardControl { Header = panel });
    }

    private TextBox Selectable(string text, string style, string name, double size)
    {
        var box = new TextBox { Text = text, Style = Named(style), FontSize = size };
        AutomationProperties.SetName(box, name);
        return box;
    }

    private void AddLink(string title, string text, string address, SymbolRegular icon)
    {
        if (address.Length > 0)
        {
            Card(title, text, icon).Click += (_, _) => OpenPage(address);
        }
    }

    private SettingCard Card(string title, string text, SymbolRegular icon)
    {
        var card = new SettingCard { Content = Lines(title, text), Icon = new SymbolIcon(icon) };
        AutomationProperties.SetName(card, title);
        AutomationProperties.SetHelpText(card, text);
        WorkPanel.Children.Add(card);
        return card;
    }

    private StackPanel Lines(string title, string text)
    {
        var lines = new StackPanel();
        lines.Children.Add(new TextBlock { Text = KoreanWords.Keep(title), Style = Named("CardTitle") });
        if (text.Length > 0)
        {
            lines.Children.Add(new TextBlock { Text = KoreanWords.Keep(text), Style = Named("CardDescription") });
        }
        return lines;
    }

    private void Add(TextBlock block, string text)
    {
        block.Text = KoreanWords.Keep(text);
        AutomationProperties.SetName(block, text);
        WorkPanel.Children.Add(block);
    }

    private Style Named(string key) => (Style)FindResource(key);

    /// <summary>Opens a page in the browser. The list has no other addresses than https ones.</summary>
    private static void OpenPage(string address)
    {
        if (!address.StartsWith("https://", StringComparison.Ordinal))
        {
            return;
        }
        try
        {
            Process.Start(new ProcessStartInfo(address) { UseShellExecute = true })?.Dispose();
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            // No program opens pages on this computer. The address is on the card.
        }
    }
}
