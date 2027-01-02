using System.IO;
using System.IO.Compression;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using Dsx.Settings.Licences;
using Xunit;

namespace Dsx.Settings.Shared.Tests;

/// <summary>The list of works that the licence screen shows, from files as a package has them.</summary>
public sealed class LicencesTests : IDisposable
{
    private const string Mit = "Copyright (c) 2014 Ann\n\nPermission is hereby granted, free of charge.";

    private readonly string _root = Path.Combine(Path.GetTempPath(), Path.GetRandomFileName());

    public void Dispose()
    {
        if (Directory.Exists(_root))
        {
            Directory.Delete(_root, true);
        }
    }

    /// <summary>A folder with a list, as licences/listing.py writes one.</summary>
    private string Folder(string name, params (string Work, string[] Texts)[] works)
    {
        var folder = Directory.CreateDirectory(Path.Combine(_root, name)).FullName;
        var packed = new MemoryStream();
        var listed = new List<string>();
        foreach (var (work, texts) in works)
        {
            var places = new List<string>();
            foreach (var text in texts)
            {
                var at = packed.Length;
                using (var zip = new GZipStream(packed, CompressionMode.Compress, true))
                {
                    var bytes = Encoding.UTF8.GetBytes(text + "\n\n");
                    zip.Write(bytes, 0, bytes.Length);
                }
                places.Add($"{{\"title\":\"LICENSE\",\"at\":{at},\"size\":{packed.Length - at}}}");
            }
            listed.Add($"{{{work},\"texts\":[{string.Join(",", places)}]}}");
        }
        File.WriteAllBytes(Path.Combine(folder, LicenceList.TextsName), packed.ToArray());
        File.WriteAllText(Path.Combine(folder, LicenceList.FileName), $"{{\"format\":1,\"product\":\"{name}\",\"works\":[{string.Join(",", listed)}]}}");
        return folder;
    }

    private static string Work(string id, string name, string group, string holders = "\"Copyright (c) 2014 Ann\"", string more = "") =>
        $"\"id\":\"{id}\",\"name\":\"{name}\",\"group\":\"{group}\",\"licence\":\"MIT\",\"licence_name\":\"MIT License OR Apache License 2.0\",\"holders\":[{holders}]{more}";

    private string Product() => Folder("one",
        (Work("linux", "Linux", "foundation", "\"Copyright (C) 1991, 1992 Linus Torvalds\"",
            ",\"purpose\":{\"en\":\"The kernel\",\"ko\":\"커널\"},\"offer\":\"beside it\",\"changes\":\"https://example.invalid/patches\""), new[] { "GPL" }),
        (Work("rust", "Rust", "foundation"), new[] { Mit }),
        (Work("crate:b@1", "beta", "library", more: ",\"version\":\"1.0.0\",\"about\":\"Reads things\""), new[] { Mit, "한글 고지" }),
        (Work("crate:a@1", "Alpha", "library", "\"(c) A\",\"(c) B\",\"(c) Jürgen\""), new[] { Mit }),
        (Work("rust:part", "gimli", "library", more: ",\"of\":\"rust\""), new[] { Mit }));

    private static LicencesModel Model(string language, params string[] folders) =>
        new(new LicenceWords(language), folders.Select(folder => new LicenceFolder(folder)).ToList());

    private static WorksPage Page(LicencesModel model) => Assert.IsType<WorksPage>(model.Shown);

    private static List<WorkRow> Works(LicencesModel model) => Page(model).Rows.OfType<WorkRow>().ToList();

    [Fact]
    public void x_nfr6_the_list_thanks_first_and_puts_the_large_works_above_the_others()
    {
        var model = Model("ko", Product());
        var rows = Page(model).Rows;
        Assert.Equal(new LicenceWords("ko")["Thanks"], Assert.IsType<ThanksRow>(rows[0]).Text);
        Assert.IsType<HeadingRow>(rows[1]);
        Assert.Equal(new[] { "Linux", "Rust" }, rows.OfType<FoundationRow>().Select(row => row.Name));
        Assert.Equal(new[] { "Alpha", "beta" }, rows.OfType<SmallRow>().Select(row => row.Name));
        // What a work is made of is found in that work, and is not in the list twice.
        Assert.DoesNotContain(rows.OfType<WorkRow>(), row => row.Name == "gimli");
        Assert.Contains("(2)", rows.OfType<HeadingRow>().First().Text);
    }

    [Fact]
    public void x_nfr6_a_row_says_whose_it_is_what_it_does_and_its_licence()
    {
        var linux = Works(Model("ko", Product()))[0];
        Assert.Equal("커널", linux.Detail);
        Assert.Equal("Copyright (C) 1991, 1992 Linus Torvalds", linux.Holders);
        Assert.Equal("MIT License 또는 Apache License 2.0", linux.Licence);
        foreach (var part in new[] { "Linux", "커널", "Linus Torvalds", "MIT License" })
        {
            Assert.Contains(part, linux.Spoken);
        }
        // The first one is named, and how many more there are.
        Assert.Equal("(c) A (+2)", Works(Model("en", Product())).Single(row => row.Name == "Alpha").Holders);
        // A language without a purpose of its own reads it in English.
        Assert.Equal("The kernel", Works(Model("de", Product()))[0].Detail);
    }

    [Fact]
    public void x_nfr6_a_text_is_read_whole_and_as_it_is()
    {
        var work = Works(Model("en", Product())).Single(row => row.Name == "beta").Work;
        Assert.Equal(new[] { Mit, "한글 고지" }, work.Texts.Select(text => text.Read()));
        File.Delete(work.Texts[0].File);
        Assert.Throws<FileNotFoundException>(() => work.Texts[0].Read());
    }

    [Fact]
    public void x_nfr6_a_search_looks_at_names_holders_and_licences()
    {
        var model = Model("en", Product());
        var page = Page(model);
        void Finds(string search, params string[] names)
        {
            page.Search = search;
            Assert.Equal(names, page.Rows.OfType<WorkRow>().Select(row => row.Name));
        }
        Finds("torvalds", "Linux");
        Finds("jurgen", "Alpha");
        // The row shows the one that was searched for.
        Assert.Equal("(c) Jürgen (+2)", page.Rows.OfType<WorkRow>().Single().Holders);
        Finds("apache mit", "Linux", "Rust", "Alpha", "beta");
        Finds("reads", "beta");
        Assert.DoesNotContain(page.Rows, row => row is ThanksRow);
        Assert.Contains("1", page.Found);
        Finds("nobody at all");
        Assert.IsType<NothingRow>(Assert.Single(page.Rows));
        Finds("", "Linux", "Rust", "Alpha", "beta");
        Assert.Equal("", page.Found);
        Assert.IsType<ThanksRow>(page.Rows[0]);
    }

    [Fact]
    public void x_nfr6_the_way_back_ends_where_it_began()
    {
        var model = Model("en", Product());
        var list = Page(model);
        list.Search = "rust";
        var rust = Works(model).Single().Work;
        model.Open(rust);
        Assert.Same(rust, model.Shown);
        Assert.Equal(1, model.Parts(rust));
        model.OpenParts(rust);
        Assert.Equal("Rust", Page(model).Title);
        // The list of parts has the parts and nothing else.
        Assert.Equal("gimli", Assert.IsType<SmallRow>(Assert.Single(Page(model).Rows)).Name);
        Assert.True(model.Back());
        Assert.Same(rust, model.Shown);
        Assert.True(model.Back());
        Assert.Same(list, model.Shown);
        Assert.Equal("rust", list.Search);
        Assert.False(model.Back());
    }

    [Fact]
    public void x_nfr6_a_work_may_have_its_parts_in_another_list()
    {
        var image = Folder("image", (Work("android:0", "libone (+2)", "library"), new[] { "of Android" }));
        var product = Folder("android", (Work("android", "Android", "foundation", more: ",\"more\":\"image\""), new[] { Mit }));
        var folders = new[] { new LicenceFolder(product) };
        var model = new LicencesModel(new LicenceWords("en"), folders, name => name == "image" ? new LicenceFolder(image) : null);
        var android = Works(model).Single().Work;
        Assert.True(model.HasMore(android));
        model.Open(android);
        model.OpenParts(android);
        Assert.Equal("of Android", Works(model).Single().Work.Texts.Single().Read());
        // An image that came without a list has none to open.
        var without = new LicencesModel(new LicenceWords("en"), folders, _ => new LicenceFolder(_root));
        Assert.False(without.HasMore(android));
        Assert.Equal(0, without.Parts(android));
    }

    [Fact]
    public void x_nfr6_what_several_products_have_is_listed_once_with_their_names()
    {
        var one = Folder("DSL", (Work("crate:a@1", "alpha", "library"), new[] { Mit }), (Work("glibc", "glibc", "part", more: ",\"offer\":\"one\""), new[] { "LGPL" }));
        var two = Folder("DSG", (Work("crate:a@1", "alpha", "library"), new[] { Mit }), (Work("glibc", "glibc", "part", more: ",\"offer\":\"two\""), new[] { "LGPL" }));
        var works = LicenceList.Read(new[] { new LicenceFolder(one, "DSL"), new LicenceFolder(two, "DSG"), new LicenceFolder(_root, "none") }, "en");
        Assert.Equal(new[] { "DSL", "DSG" }, works.Single(work => work.Name == "alpha").Products);
        // Each of these says where the source of its own is.
        Assert.Equal(new[] { "one", "two" }, works.Where(work => work.Name == "glibc").Select(work => work.Offer));
    }

    [Fact]
    public void x_nfr6_an_installation_without_a_list_says_where_it_should_be()
    {
        var page = Page(Model("en", Path.Combine(_root, "nothing")));
        Assert.Contains("nothing", page.Missing);
        Assert.Contains(page.Rows, row => row is NothingRow { Text: var text } && text.Contains("nothing"));
        Assert.Empty(page.Rows.OfType<WorkRow>());
    }

    [Fact]
    public void x_nfr6_every_word_the_screen_asks_for_is_in_its_table()
    {
        var assembly = typeof(LicenceWords).Assembly;
        using var stream = assembly.GetManifestResourceStream("licences/en.json")!;
        var words = JsonSerializer.Deserialize<Dictionary<string, string>>(stream)!;
        foreach (var file in new[] { "LicencesView.xaml.cs", "LicencesModel.cs", "LicenceWords.cs" })
        {
            using var source = new StreamReader(typeof(LicencesTests).Assembly.GetManifestResourceStream($"licences/{file}")!);
            foreach (Match asked in Regex.Matches(source.ReadToEnd(), @"[wW]ords(?:\[|\.Fill\()""(\w+)""|this\[""(\w+)""\]"))
            {
                Assert.Contains(asked.Groups.Cast<Group>().Skip(1).Single(one => one.Success).Value, words.Keys);
            }
        }
        Assert.All(UiLanguage.All, language => Assert.NotNull(assembly.GetManifestResourceStream($"licences/{language.Tag}.json")));
    }
}
