using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;

namespace YyIme;

internal sealed record Entry(string Label, string Description, string? Replacement = null,
    int Start = 0, int Length = 0)
{
    public override string ToString() => Label;
}

internal sealed class CommandCatalog
{
    private sealed record Option(string[] Names, string Description, string? Value);
    private sealed record Example(string Text, string Description);
    private sealed record Spec(string[] Names, string Description)
    {
        public List<Spec> Subcommands { get; } = new();
        public List<Option> Options { get; } = new();
        public List<Example> Examples { get; } = new();
    }
    private sealed record Word(string Text, int Start, int End);

    private readonly List<Spec> commands = new();
    private readonly StringComparison comparison;
    private readonly bool linux;
    private static readonly HashSet<string> Wrappers = new() { "sudo", "env", "nohup", "time", "watch", "xargs" };

    public CommandCatalog(string path, bool linux)
    {
        this.linux = linux;
        comparison = linux ? StringComparison.Ordinal : StringComparison.OrdinalIgnoreCase;
        Spec? root = null;
        Spec? current = null;
        foreach (var raw in File.ReadLines(path))
        {
            var line = raw.Trim();
            if (line.Length == 0 || line[0] == '#') continue;
            var split = line.LastIndexOf(" | ", StringComparison.Ordinal);
            if (split < 3) throw new InvalidDataException($"{path}: {line}");
            var label = line[2..split].Trim();
            var description = line[(split + 3)..];
            switch (line[0])
            {
                case '@':
                    current = root = new(label.Split(", "), description);
                    commands.Add(root);
                    break;
                case '>' when root is not null:
                    current = new(label.Split(", "), description);
                    root.Subcommands.Add(current);
                    break;
                case '-' when current is not null:
                    var value = label.IndexOf('<');
                    current.Options.Add(value < 0
                        ? new(label.Split(", "), description, null)
                        : new(label[..value].TrimEnd().Split(", "), description, label[(value + 1)..^1]));
                    break;
                case '!' when current is not null:
                    current.Examples.Add(new(label, description));
                    break;
                default: throw new InvalidDataException($"{path}: {line}");
            }
        }
    }

    private bool Starts(string text, string prefix) => text.StartsWith(prefix, comparison);
    private bool Equal(string a, string b) => string.Equals(a, b, comparison);
    private Spec? Find(IEnumerable<Spec> specs, string name) =>
        specs.FirstOrDefault(c => c.Names.Any(n => Equal(n, name)));

    public IReadOnlyList<Entry> Explain(string query, int caret)
    {
        var words = Tokenize(query, caret);
        var typing = words.Count > 0 && words[^1].End == caret ? words[^1] : new("", caret, caret);
        var commandIndex = 0;
        while (linux && commandIndex < words.Count && IsAssignment(words[commandIndex].Text))
            commandIndex++;
        if (commandIndex >= words.Count) return Names(typing);
        var commandWord = words[commandIndex];
        var command = Find(commands, commandWord.Text);
        if (command is null)
            return commandWord == typing ? Names(typing) : Array.Empty<Entry>();

        if (linux)
        {
            while (Wrappers.Contains(commandWord.Text))
            {
                var next = commandIndex + 1;
                while (next < words.Count)
                {
                    var arg = words[next].Text;
                    if (IsAssignment(arg)) { next++; continue; }
                    if (!arg.StartsWith('-')) break;
                    var option = FindOption(command.Options, arg);
                    if (words[next] == typing || (option?.Value is not null && next + 1 >= words.Count))
                        break;
                    next += option?.Value is null || arg.Contains('=') ? 1 : 2;
                }
                if (next >= words.Count)
                {
                    return commandWord == typing ? Describe(command, commandWord, typing, words, commandIndex, caret)
                        : Names(typing);
                }
                if (words[next].Text.StartsWith('-')) break;
                commandIndex = next;
                commandWord = words[next];
                command = Find(commands, commandWord.Text);
                if (command is null) return Names(typing);
            }
        }
        return Describe(command, commandWord, typing, words, commandIndex, caret);
    }

    private Entry[] Names(Word typing) => commands
        .SelectMany(c => c.Names.Where(n => Starts(n, typing.Text) && (typing.Text.Length > 0 || n == c.Names[0]))
            .Select(n => Replace(n, n == c.Names[0] ? c.Description : $"{c.Description}（{c.Names[0]}）", n + " ", typing)))
        .ToArray();

    private IReadOnlyList<Entry> Describe(Spec command, Word commandWord, Word typing,
        List<Word> words, int index, int caret)
    {
        var results = new List<Entry>
        {
            new(string.Join(", ", command.Names), command.Description)
        };
        Spec? sub = null;
        var actualOptions = new List<(Word Word, Option Option)>();
        Option? waiting = null;
        bool endOfOptions = false;
        bool positionalSeen = false;
        for (int i = index + 1; i < words.Count; i++)
        {
            var word = words[i];
            if (waiting is not null)
            {
                if (word == typing) break;
                waiting = null;
                continue;
            }
            if (word.Text == "--" && linux)
            {
                endOfOptions = true;
                continue;
            }
            var option = endOfOptions ? null : FindOption(sub?.Options, word.Text) ?? FindOption(command.Options, word.Text);
            if (option is not null)
            {
                var name = word.Text.Split('=', ':')[0];
                var exact = option.Names.Any(n => Equal(n, name));
                if (!exact)
                {
                    var activeOptions = sub?.Options.Concat(command.Options) ?? command.Options;
                    foreach (var flag in name[1..])
                    {
                        var matched = activeOptions.FirstOrDefault(o => o.Names.Contains("-" + flag));
                        if (matched is not null) actualOptions.Add((word, matched));
                    }
                }
                else actualOptions.Add((word, option));

                if (option.Value is not null && !word.Text.Contains(linux ? '=' : ':') && word != typing)
                    waiting = option;
                continue;
            }
            if (sub is null && !positionalSeen && !endOfOptions)
            {
                sub = Find(command.Subcommands, word.Text);
                if (sub is not null)
                {
                    results.Add(new(sub.Names[0], sub.Description));
                    continue;
                }
                if (!word.Text.StartsWith('-') && word != typing) positionalSeen = true;
            }
        }

        foreach (var (word, option) in actualOptions)
            results.Add(new(OptionLabel(option), option.Description));
        if (typing != commandWord && !endOfOptions)
        {
            var active = sub?.Options.Concat(command.Options) ?? command.Options;
            var separator = typing.Text.IndexOf(linux ? '=' : ':');
            if (separator > 0)
            {
                waiting = FindOption(active, typing.Text);
                typing = new(typing.Text[(separator + 1)..], typing.Start + separator + 1, typing.End);
            }
            if (waiting is not null && waiting.Value is not null)
            {
                var values = waiting.Value.Split(',');
                if (values.Length == 1) results.Add(new($"<{waiting.Value}>", waiting.Description));
                else results.AddRange(values.Where(v => Starts(v, typing.Text))
                    .Select(v => Replace(v, waiting.Description, v + " ", typing)));
            }
            else
            {
                if (sub is null && !positionalSeen)
                    results.AddRange(command.Subcommands.SelectMany(s => s.Names.Where(n => Starts(n, typing.Text))
                        .Select(n => Replace(n, s.Description, n + " ", typing))));
                AddOptions(results, active, typing, actualOptions.Where(o => o.Word != typing).Select(o => o.Option));
            }
        }
        else if (typing == commandWord)
        {
            var afterCommand = new Word("", caret, caret);
            results.AddRange(command.Subcommands.Select(s =>
                Replace(s.Names[0], s.Description, " " + s.Names[0] + " ", afterCommand)));
            AddOptions(results, command.Options, afterCommand, Array.Empty<Option>(), needsSeparator: true);
        }

        foreach (var example in sub?.Examples ?? command.Examples)
            results.Add(new(example.Text, example.Description, example.Text, commandWord.Start, caret - commandWord.Start));
        return results.Distinct().ToArray();
    }

    private void AddOptions(List<Entry> results, IEnumerable<Option> options, Word typing,
        IEnumerable<Option> used, bool needsSeparator = false)
    {
        var available = options.Except(used).ToArray();
        var prefix = typing.Text;
        foreach (var option in available)
        {
            var matches = option.Names.Where(n => Starts(n, prefix)).ToArray();
            if (matches.Length == 0) continue;
            var name = matches.FirstOrDefault(n => Equal(n, prefix)) ?? matches[0];
            var label = OptionLabel(option with { Names = matches });
            var replacement = (needsSeparator ? " " : "") + name + " ";
            results.Add(Replace(label, option.Description, replacement, typing));
        }
        if (linux && prefix.Length >= 2 && prefix[0] == '-' && prefix[1] != '-' &&
            prefix[1..].All(c => available.Any(o => o.Value is null && o.Names.Contains("-" + c))))
        {
            foreach (var option in available)
            {
                var shortName = option.Names.FirstOrDefault(n => n.Length == 2 && n[0] == '-');
                if (shortName is null || prefix.Contains(shortName[1])) continue;
                var bundle = prefix + shortName[1];
                results.Add(Replace(bundle, option.Description, bundle + (option.Value is null ? "" : " "), typing));
            }
        }
    }

    private Option? FindOption(IEnumerable<Option>? options, string token)
    {
        if (options is null || token.Length < 2) return null;
        var name = token.Split(linux ? '=' : ':')[0];
        var direct = options.FirstOrDefault(o => o.Names.Any(n => Equal(n, name)));
        if (direct is not null || !linux || name.Length < 3 || name[0] != '-' || name[1] == '-') return direct;
        var flags = name[1..].Select(c => options.FirstOrDefault(o => o.Names.Contains("-" + c))).ToArray();
        return flags.Take(flags.Length - 1).All(f => f is { Value: null }) ? flags[^1] : null;
    }

    private static bool IsAssignment(string text) => Regex.IsMatch(text, @"^[A-Za-z_][A-Za-z0-9_]*=");
    private static Entry Replace(string label, string description, string text, Word word) =>
        new(label, description, text, word.Start, word.End - word.Start);
    private static string OptionLabel(Option o) =>
        string.Join(", ", o.Names) + (o.Value is null ? "" : $" <{o.Value}>");

    private List<Word> Tokenize(string text, int caret)
    {
        var words = new List<Word>();
        var start = -1;
        char quote = '\0';
        var prompt = Regex.Match(text[..caret], @"^(?:PS [^>\r\n]*> ?|\S+@\S+?[:~ ][^$#%\r\n]*[$#%] |[$#%] )");
        for (int i = prompt.Length; i < caret; i++)
        {
            char c = text[i];
            if (c == (linux ? '\\' : '\u0060') && quote != '\'' && i + 1 < caret)
            {
                if (start < 0) start = i;
                i++;
                continue;
            }
            if (quote != '\0')
            {
                if (c == quote) quote = '\0';
                continue;
            }
            if (c is '"' or '\'')
            {
                if (start < 0) start = i;
                quote = c;
                continue;
            }
            if (c is '|' or ';' or '\r' or '\n' or '(' or '{' ||
                (c == '&' && (i == 0 || text[i - 1] != '>') && (i + 1 >= caret || text[i + 1] != '>')))
            {
                words.Clear();
                start = -1;
            }
            else if (char.IsWhiteSpace(c))
            {
                if (start >= 0) words.Add(new(text[start..i], start, i));
                start = -1;
            }
            else if (start < 0) start = i;
        }
        if (start >= 0) words.Add(new(text[start..caret], start, caret));
        return words;
    }
}
