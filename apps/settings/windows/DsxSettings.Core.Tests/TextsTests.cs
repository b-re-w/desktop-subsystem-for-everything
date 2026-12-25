using System.IO;
using System.Text.RegularExpressions;
using Xunit;

namespace Dsx.Settings.Core.Tests;

public class TextsTests
{
    public static IEnumerable<object[]> Languages => UiLanguage.All.Select(one => new object[] { one.Tag });

    private static string Page(string name)
    {
        using var stream = typeof(TextsTests).Assembly.GetManifestResourceStream($"pages/{name}.xaml")!;
        return new StreamReader(stream).ReadToEnd();
    }

    [Theory]
    [MemberData(nameof(Languages))]
    public void x_fr20_every_language_has_every_text_with_its_places(string tag)
    {
        static string Places(string text) =>
            string.Join(",", Regex.Matches(text, @"\{\d\}").Cast<Match>().Select(match => match.Value).OrderBy(one => one));

        var english = Texts.Table(UiLanguage.English);
        var table = Texts.Table(UiLanguage.FromTag(tag)!);
        Assert.Equal(english.Keys.OrderBy(key => key), table.Keys.OrderBy(key => key));
        Assert.All(table, text =>
        {
            Assert.False(string.IsNullOrWhiteSpace(text.Value));
            Assert.Equal(Places(english[text.Key]), Places(text.Value));
        });
    }

    [Fact]
    public void x_fr20_every_text_a_page_names_is_there()
    {
        var english = Texts.Table(UiLanguage.English);
        foreach (var page in new[] { "MainWindow", "InstancesView", "InstanceView" })
        {
            var named = Regex.Matches(Page(page), @"\{l:Text (\w+)\}").Cast<Match>().Select(match => match.Groups[1].Value).ToList();
            Assert.NotEmpty(named);
            Assert.All(named, key => Assert.Contains(key, english.Keys));
        }
    }

    [Fact]
    public void x_fr22_the_app_shows_winfsps_notice_with_its_link()
    {
        var page = Page("InstancesView");
        Assert.Contains("Text=\"WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos\"", page);
        Assert.Contains("NavigateUri=\"https://github.com/winfsp/winfsp\"", page);
    }
}
