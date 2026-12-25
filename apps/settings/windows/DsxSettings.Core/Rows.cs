using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Globalization;

namespace Dsx.Settings.Core;

/// <summary>Something the pages show, whose every value may have changed at once.</summary>
public abstract class Shown : INotifyPropertyChanged
{
    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>Has the page read every value again.</summary>
    protected internal void Changed() => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty));
}

/// <summary>A row that shows one <typeparamref name="T"/>, and stays the same row while that
/// changes, so that the keyboard's focus and what is being typed stay too.</summary>
public abstract class Row<T> : Shown
{
    private T _value;

    protected Row(T value) => _value = value;

    public T Value
    {
        get => _value;
        internal set
        {
            // Nothing is drawn or typed over for a report of something else.
            if (!Same(_value, value))
            {
                _value = value;
                Updated();
                Changed();
            }
        }
    }

    protected virtual bool Same(T before, T after) => EqualityComparer<T>.Default.Equals(before, after);

    protected virtual void Updated()
    {
    }
}

public static class RowLists
{
    /// <summary>Makes <paramref name="rows"/> show <paramref name="values"/>, in their order. The
    /// row of a value that was shown stays; the others come and go.</summary>
    public static void Show<TRow, T>(this ObservableCollection<TRow> rows, IReadOnlyList<T> values,
        Func<T, object> key, Func<T, TRow> make) where TRow : Row<T>
    {
        var wanted = new HashSet<object>(values.Select(key));
        for (var i = rows.Count - 1; i >= 0; i--)
        {
            if (!wanted.Contains(key(rows[i].Value)))
            {
                rows.RemoveAt(i);
            }
        }
        for (var i = 0; i < values.Count; i++)
        {
            var at = i;
            while (at < rows.Count && !key(rows[at].Value).Equals(key(values[i])))
            {
                at++;
            }
            if (at == rows.Count)
            {
                rows.Insert(i, make(values[i]));
                continue;
            }
            if (at != i)
            {
                rows.Move(at, i);
            }
            rows[i].Value = values[i];
        }
    }
}

/// <summary>An installed system: its entry in the list, and its page.</summary>
public sealed class InstanceRow : Row<Instance>
{
    private readonly ITextSource _text;
    private readonly Action<string> _failed;

    public InstanceRow(Kind kind, ISubsystem program, ITextSource text, Action<string> failed, Instance value)
        : base(value)
    {
        Kind = kind;
        Program = program;
        _text = text;
        _failed = failed;
        Updated();
    }

    public Kind Kind { get; }
    private ISubsystem Program { get; }

    public string Name => Value.Name;
    public string KindText => _text.Get("Kind_" + Kind.Tag);
    public string StateText => _text.Get("State_" + Value.State);
    public bool IsSandbox => Value.Sandbox;
    public string Problem => Value.Problem;
    public bool HasProblem => Value.Problem.Length > 0;
    public string Spoken => AccessibleText.ItemName(_text, Name, IsSandbox
        ? AccessibleText.ItemName(_text, _text.Get("Sandbox"), StateText)
        : StateText);

    /// <summary>Whether this one opens when none is named.</summary>
    public bool IsDefault => Value.Default;
    public bool IsNotDefault => !Value.Default;

    public ObservableCollection<OptionRow> Options { get; } = new();
    public ObservableCollection<PortRow> Ports { get; } = new();
    public bool HasNoPorts => Ports.Count == 0;
    public ObservableCollection<ShareRow> Shares { get; } = new();
    public ObservableCollection<FolderRow> Folders { get; } = new();

    // The lists of two equal reports are two lists.
    protected override bool Same(Instance before, Instance after) => false;

    protected override void Updated()
    {
        Options.Show(Value.Options, option => option.Name, option => new OptionRow(this, _text, option));
        Ports.Show(Value.Ports, port => port.Number, port => new PortRow(this, _text, port));
        Shares.Show(Value.Shares, share => share.Name, share => new ShareRow(this, _text, share));
        Folders.Show(Value.Folders, folder => folder, folder => new FolderRow(this, folder));
    }

    /// <summary>Has the subsystem change something of this system. What changed is told by its
    /// program, as any other change is.</summary>
    internal async Task<bool> DoAsync(string what, params string[] rest)
    {
        var why = await Program.DoAsync(new[] { what, Value.Id }.Concat(rest).ToArray());
        if (why is not null)
        {
            _failed(why);
        }
        return why is null;
    }

    internal void Refuse(string why) => _failed(why);

    /// <summary>Makes this system the one that opens when none is named.</summary>
    public async Task MakeDefaultAsync()
    {
        if (!await DoAsync("set-default"))
        {
            Changed();
        }
    }

    /// <summary>Shares one of the host's folders with this system.</summary>
    public Task AddFolderAsync(string folder) => DoAsync("share", folder, "on");
}

/// <summary>A setting of a system.</summary>
public sealed class OptionRow : Row<Option>
{
    private readonly InstanceRow _owner;
    private readonly ITextSource _text;

    public OptionRow(InstanceRow owner, ITextSource text, Option value) : base(value)
    {
        _owner = owner;
        _text = text;
    }

    public string Title => _text.Get("Option_" + Value.Name);
    public bool IsSwitch => Value.IsSwitch;
    public bool IsText => !Value.IsSwitch;
    public bool IsOn => Value.Value == "on";
    public string Text => Value.IsSwitch ? "" : Value.Value;
    /// <summary>Whether this is the default user, and nobody is yet.</summary>
    public bool NeedsUser => Value.Name == "default-user" && Text.Length == 0;
    public string SetUpName => AccessibleText.ItemName(_text, _text.Get("User_SetUp"), Title);

    /// <summary>Opens a terminal window that asks for the default user.</summary>
    public Task SetUpUserAsync() => _owner.DoAsync("set-up-user");

    /// <summary>Gives the setting the value that was typed. An empty one is what it is without a
    /// choice, except for a command, which there is then none of.</summary>
    public async Task SetTextAsync(string typed)
    {
        typed = typed.Trim();
        if (typed == Text || !await SetAsync(typed.Length > 0 || Value.Name == "boot-command" ? typed : "--reset"))
        {
            Changed();
        }
    }

    public async Task SetOnAsync(bool on)
    {
        if (!await SetAsync(on ? "on" : "off"))
        {
            Changed();
        }
    }

    private Task<bool> SetAsync(string value) => _owner.DoAsync("option", Value.Name, value);
}

/// <summary>A port of a system.</summary>
public sealed class PortRow : Row<Port>
{
    private readonly InstanceRow _owner;
    private readonly ITextSource _text;

    public PortRow(InstanceRow owner, ITextSource text, Port value) : base(value)
    {
        _owner = owner;
        _text = text;
    }

    private string Format(string key, object value) =>
        string.Format(CultureInfo.InvariantCulture, _text.Get(key), value);

    public string Title => Format("Port_Name", Value.Number);
    public string ProgramText => Value.Listening ? Format("Port_Listening", Value.Program) : _text.Get("Port_Idle");
    public bool IsOpen => Value.Open;
    public string HostPort => Value.HostPort.ToString(CultureInfo.InvariantCulture);
    public string HostPortName => AccessibleText.ItemName(_text, _text.Get("Port_Host"), Title);
    public bool CanChange => Value.Changeable;
    public bool IsTaken => Value.Taken;
    public string TakenText => Format("Port_Taken", Value.HostPort);

    /// <summary>Opens or closes the port. The host's port stays the one chosen.</summary>
    public async Task SetOpenAsync(bool open)
    {
        if (!await _owner.DoAsync("port", Value.Number.ToString(CultureInfo.InvariantCulture), open ? "on" : "off"))
        {
            Changed();
        }
    }

    /// <summary>Gives the port the number that was typed on the host.</summary>
    public async Task SetHostPortAsync(string typed)
    {
        typed = typed.Trim();
        if (typed == HostPort)
        {
            Changed();
            return;
        }
        if (!int.TryParse(typed, NumberStyles.None, CultureInfo.InvariantCulture, out var port) || port is < 1 or > 65535)
        {
            _owner.Refuse(_text.Get("Port_Invalid"));
            Changed();
            return;
        }
        if (!await _owner.DoAsync("port", Value.Number.ToString(CultureInfo.InvariantCulture),
                Value.Open ? "on" : "off", port.ToString(CultureInfo.InvariantCulture)))
        {
            Changed();
        }
    }
}

/// <summary>The host's drives or one of its standard folders.</summary>
public sealed class ShareRow : Row<Share>
{
    private readonly InstanceRow _owner;
    private readonly ITextSource _text;

    public ShareRow(InstanceRow owner, ITextSource text, Share value) : base(value)
    {
        _owner = owner;
        _text = text;
    }

    public string Title => _text.Get("Share_" + Value.Name);
    public bool IsOn => Value.On;

    public async Task SetAsync(bool on)
    {
        if (!await _owner.DoAsync("share", Value.Name, on ? "on" : "off"))
        {
            Changed();
        }
    }
}

/// <summary>A folder of the host's that the user shared by its path.</summary>
public sealed class FolderRow : Row<string>
{
    private readonly InstanceRow _owner;

    public FolderRow(InstanceRow owner, string value) : base(value) => _owner = owner;

    public string Path => Value;

    public Task RemoveAsync() => _owner.DoAsync("share", Value, "off");
}
