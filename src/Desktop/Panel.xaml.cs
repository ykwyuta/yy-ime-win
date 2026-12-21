using Microsoft.Win32;
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Threading;
using Forms = System.Windows.Forms;

namespace YyIme;

public partial class Panel : Window
{
    private readonly CommandCatalog linux = new(LocalData.Asset("commands/linux.txt"), true);
    private readonly CommandCatalog powershell = new(LocalData.Asset("commands/powershell.txt"), false);
    private readonly List<Phrase> phrases = LocalData.Phrases();
    private List<Snippet> snippets = LocalData.Load("snippets.json", new List<Snippet>());
    private Vault vault = new();
    private bool hasVault = Vault.Exists;
    private readonly DispatcherTimer vaultTimer = new() { Interval = TimeSpan.FromSeconds(60) };
    private readonly Forms.NotifyIcon tray;
    private HwndSource? source;
    private WindowsInput.Target? target;
    private Task<string>? selectionRead;
    private bool ready, exiting, changingSnippets, unlocking, inserting;
    private int vaultGeneration, passwordFailures;
    private DateTime nextUnlock;
    private Snippet? editing;

    public Panel()
    {
        InitializeComponent();
        ready = true;
        RefreshCommands(null, null);
        RefreshWords(null, null);
        RefreshSnippetCategories();
        vaultTimer.Tick += (_, _) => CloseVault("定型文の保管庫を施錠しました。");

        var trayMenu = new Forms.ContextMenuStrip();
        trayMenu.Items.Add("開く", null, (_, _) => ShowPanel());
        trayMenu.Items.Add("終了", null, (_, _) =>
        {
            exiting = true;
            Close();
            Application.Current.Shutdown();
        });
        tray = new Forms.NotifyIcon
        {
            Text = "YY IME  •  Ctrl+Alt+K",
            Icon = System.Drawing.SystemIcons.Application,
            Visible = true,
            ContextMenuStrip = trayMenu
        };
        tray.DoubleClick += (_, _) => ShowPanel();
    }

    protected override void OnSourceInitialized(EventArgs e)
    {
        base.OnSourceInitialized(e);
        source = HwndSource.FromHwnd(new WindowInteropHelper(this).Handle);
        source.AddHook(Hotkey);
        if (!WindowsInput.Register(source.Handle))
            Status.Text = "Ctrl+Alt+K を登録できません。通知領域からパネルを開けます。";
    }

    private nint Hotkey(nint hwnd, int message, nint id, nint data, ref bool handled)
    {
        if (message == WindowsInput.HotkeyMessage && id == WindowsInput.HotkeyId)
        {
            handled = true;
            _ = ShowFromSelection();
        }
        return 0;
    }

    private async Task ShowFromSelection()
    {
        if (source is null || inserting) return;
        var origin = WindowsInput.Capture(source.Handle);
        if (origin is null)
        {
            ShowPanel();
            return;
        }

        // UI Automation providers belong to other processes and can be slow.
        string selection = "";
        if (selectionRead is not { IsCompleted: false })
        {
            selectionRead = Task.Run(() => WindowsInput.SelectedText(origin));
            try { selection = await selectionRead.WaitAsync(TimeSpan.FromMilliseconds(500)); }
            catch (TimeoutException) { }
            catch (Exception e) when (e is InvalidOperationException or COMException) { }
        }
        if (!origin.SameFocus()) return;
        target = origin;
        CloseVault();
        if (string.IsNullOrWhiteSpace(selection))
        {
            ShowPanel();
            Status.Text = "検索語を入力してください。元のウィンドウに結果を挿入できます。";
            return;
        }
        CommandQuery.Text = selection.Length <= 4096 ? selection : "";
        WordQuery.Text = selection.Length <= 300 ? selection : "";
        bool commandHit = CommandResults.Items.Count > 0 &&
            (CommandResults.Items[0] is Entry { Replacement: null } || WordResults.Items.Count == 0);
        Tabs.SelectedItem = commandHit ? CommandTab : WordTab;
        ShowPanel();
        Status.Text = "選択テキストを取り込みました。";
    }

    private void ShowPanel()
    {
        if (!IsVisible) Show();
        if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
        Activate();
        if (Tabs.SelectedItem == CommandTab) CommandQuery.Focus();
        else if (Tabs.SelectedItem == WordTab) WordQuery.Focus();
    }

    private void WindowClosing(object? sender, CancelEventArgs e)
    {
        if (!exiting)
        {
            e.Cancel = true;
            HidePanel();
            return;
        }
        CloseVault();
        if (source is not null)
        {
            WindowsInput.Unregister(source.Handle);
            source.RemoveHook(Hotkey);
        }
        tray.ContextMenuStrip?.Dispose();
        tray.Dispose();
    }

    private void HidePanel()
    {
        CloseVault();
        Password.Clear();
        PasswordAgain.Clear();
        target = null;
        Hide();
    }

    private void WindowKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape)
        {
            HidePanel();
            e.Handled = true;
        }
        else if (e.Key == Key.Enter && (CommandQuery.IsKeyboardFocused || CommandResults.IsKeyboardFocusWithin)
            && ApplyCommand.IsEnabled)
        {
            CompleteCommand(sender, e);
            e.Handled = true;
        }
        else if (e.Key == Key.Down && (CommandQuery.IsKeyboardFocused || WordQuery.IsKeyboardFocused))
        {
            var list = CommandQuery.IsKeyboardFocused ? CommandResults : WordResults;
            if (list.SelectedItem is { } item)
            {
                list.ScrollIntoView(item);
                list.UpdateLayout();
                (list.ItemContainerGenerator.ContainerFromItem(item) as ListBoxItem)?.Focus();
                e.Handled = true;
            }
        }
        else if (e.Key == Key.Enter && (Password.IsKeyboardFocused || PasswordAgain.IsKeyboardFocused))
        {
            UnlockVault(sender, e);
            e.Handled = true;
        }
    }

    private void TabChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!ready || e.Source != Tabs) return;
        if (Tabs.SelectedItem != SnippetTab) CloseVault();
    }

    private CommandCatalog Catalog => Shell.SelectedIndex == 1 ? linux : powershell;

    private void RefreshCommands(object? sender, RoutedEventArgs? e)
    {
        if (!ready) return;
        var query = CommandQuery.Text;
        var results = Catalog.Explain(query, query.Length);
        CommandResults.ItemsSource = results;
        int lastExplanation = results.TakeWhile(r => r.Replacement is null).Count() - 1;
        CommandResults.SelectedIndex = results.Count == 0 ? -1 : Math.Max(0, lastExplanation);
        CommandSelected(null, null);
    }

    private void CommandSelected(object? sender, SelectionChangedEventArgs? e)
    {
        if (!ready) return;
        var item = CommandResults.SelectedItem as Entry;
        CommandHeading.Text = item?.Label ?? "";
        CommandDetail.Text = item?.Description ?? "カタログに一致するコマンドがありません。";
        ApplyCommand.IsEnabled = item?.Replacement is not null;
    }

    private void CompleteCommand(object sender, RoutedEventArgs e)
    {
        if (CommandResults.SelectedItem is not Entry { Replacement: string replacement } item) return;
        var query = CommandQuery.Text;
        var start = item.Start;
        if (start < 0 || item.Length < 0 || start + item.Length > query.Length) return;
        CommandQuery.Text = query[..start] + replacement + query[(start + item.Length)..];
        CommandQuery.Focus();
        CommandQuery.CaretIndex = start + replacement.Length;
    }

    private void CopyCommand(object sender, RoutedEventArgs e) => CopyText(CommandQuery.Text);
    private async void InsertCommand(object sender, RoutedEventArgs e) =>
        await InsertText(CommandQuery.Text, singleLine: true);

    private void RefreshWords(object? sender, RoutedEventArgs? e)
    {
        if (!ready) return;
        WordResults.ItemsSource = LocalData.Words(WordQuery.Text);
        WordResults.SelectedIndex = WordResults.Items.Count > 0 ? 0 : -1;
        WordSelected(null, null);
    }

    private void WordSelected(object? sender, SelectionChangedEventArgs? e)
    {
        if (!ready) return;
        var word = WordResults.SelectedItem as Entry;
        WordHeading.Text = word?.Label ?? "";
        WordDetail.Text = word?.Description ?? "内蔵辞書に見つかりません。";
    }

    private bool Secure => SourceKind.SelectedIndex == 3;
    private bool Personal => SourceKind.SelectedIndex >= 2;

    private IEnumerable<Snippet> Snippets() => SourceKind.SelectedIndex switch
    {
        2 => snippets,
        3 => vault.Items,
        _ => phrases.Select(p =>
        {
            var body = SourceKind.SelectedIndex == 0 ? p.Japanese : p.English;
            var title = body.Split('\n')[0];
            if (title.Length > 38) title = title[..37] + "…";
            return new Snippet(title, p.Category, body);
        })
    };

    private void SnippetSourceChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!ready) return;
        if (!Secure) CloseVault();
        RefreshSnippetCategories();
    }

    private void RefreshSnippetCategories(Snippet? item = null)
    {
        bool locked = Secure && !vault.IsOpen;
        var old = Category.SelectedItem as string;
        var items = Snippets().Select(s => s.Category).Distinct().OrderBy(s => s).Prepend("すべてのカテゴリ").ToList();
        changingSnippets = true;
        Category.ItemsSource = items;
        Category.SelectedIndex = item is not null ? 0 : Math.Max(0, old is null ? 0 : items.IndexOf(old));
        Category.IsEnabled = !locked;
        changingSnippets = false;

        UnlockControls.Visibility = locked ? Visibility.Visible : Visibility.Collapsed;
        SnippetEditor.Visibility = locked ? Visibility.Collapsed : Visibility.Visible;
        SnippetTitle.Visibility = Personal ? Visibility.Visible : Visibility.Collapsed;
        SnippetCategory.Visibility = Personal ? Visibility.Visible : Visibility.Collapsed;
        VaultLabel.Text = hasVault ? "保管庫のパスワード" : "保管庫を作成するパスワード（8文字以上）";
        PasswordAgain.Visibility = hasVault ? Visibility.Collapsed : Visibility.Visible;
        UnlockButton.Content = hasVault ? "解錠" : "作成して解錠";
        UnlockButton.IsEnabled = !unlocking;
        NewSnippet.Visibility = SaveSnippet.Visibility = DeleteSnippet.Visibility =
            Personal && !locked ? Visibility.Visible : Visibility.Collapsed;
        LockButton.Visibility = Secure && !locked ? Visibility.Visible : Visibility.Collapsed;
        CopySnippet.Visibility = Secure ? Visibility.Collapsed : Visibility.Visible;
        InsertSnippet.IsEnabled = !locked;
        RefreshSnippetResults(item);
    }

    private void CategoryChanged(object sender, SelectionChangedEventArgs e)
    {
        if (ready && !changingSnippets) RefreshSnippetResults();
    }

    private void RefreshSnippetResults(Snippet? item = null)
    {
        var all = Snippets();
        if (Category.SelectedIndex > 0 && Category.SelectedItem is string filter)
            all = all.Where(s => s.Category == filter);
        SnippetResults.ItemsSource = all.ToList();
        SnippetResults.SelectedItem = item;
        if (item is null) FillSnippet(null);
    }

    private void FillSnippet(Snippet? item)
    {
        editing = item;
        SnippetTitle.Text = item?.Title ?? "";
        SnippetCategory.Text = item?.Category ?? "";
        SnippetText.Text = item?.Text ?? "";
        DeleteSnippet.IsEnabled = item is not null && Personal;
    }

    private void SnippetSelected(object sender, SelectionChangedEventArgs e)
    {
        if (ready) FillSnippet(SnippetResults.SelectedItem as Snippet);
    }

    private void StartSnippet(object sender, RoutedEventArgs e)
    {
        SnippetResults.SelectedIndex = -1;
        FillSnippet(null);
        SnippetTitle.Focus();
    }

    private void StoreSnippet(object sender, RoutedEventArgs e)
    {
        if (!Personal || (Secure && !vault.IsOpen)) return;
        var title = SnippetTitle.Text.Trim();
        var body = SnippetText.Text;
        if (title.Length == 0 || string.IsNullOrWhiteSpace(body))
        {
            Status.Text = "題名と本文を入力してください。";
            return;
        }

        var category = SnippetCategory.Text.Trim();
        var item = new Snippet(title, category.Length == 0 ? "未分類" : category, body);
        var list = Snippets().ToList();
        int index = editing is null ? -1 : list.IndexOf(editing);
        if (index < 0) list.Add(item);
        else list[index] = item;
        if (PersistSnippets(list))
        {
            RefreshSnippetCategories(item);
            Status.Text = "定型文を保存しました。";
        }
    }

    private bool PersistSnippets(List<Snippet> list)
    {
        try
        {
            if (Secure) vault.Save(list);
            else
            {
                LocalData.Save("snippets.json", list);
                snippets = list;
            }
            return true;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or CryptographicException)
        {
            Status.Text = "定型文を保存できませんでした。";
            return false;
        }
    }

    private void RemoveSnippet(object sender, RoutedEventArgs e)
    {
        var item = editing;
        if (!Personal || item is null || (Secure && !vault.IsOpen)) return;
        if (MessageBox.Show(this, "選択した定型文を削除しますか？", "YY IME",
            MessageBoxButton.YesNo, MessageBoxImage.Question) != MessageBoxResult.Yes) return;
        if (Secure && !vault.IsOpen) return;
        var list = Snippets().ToList();
        if (!list.Remove(item) || !PersistSnippets(list)) return;
        RefreshSnippetCategories();
        Status.Text = "定型文を削除しました。";
    }

    private async void WriteSnippet(object sender, RoutedEventArgs e)
    {
        if (!Secure || vault.IsOpen) await InsertText(SnippetText.Text);
    }

    private void CopySnippetText(object sender, RoutedEventArgs e)
    {
        if (!Secure) CopyText(SnippetText.Text);
    }

    private async void UnlockVault(object sender, RoutedEventArgs e)
    {
        if (unlocking || !Secure) return;
        if (DateTime.UtcNow < nextUnlock)
        {
            Status.Text = "パスワードの試行回数が上限に達しました。少し待ってからお試しください。";
            return;
        }
        var password = Password.Password;
        if (password.Length == 0 || (!hasVault && (password.Length < 8 || password != PasswordAgain.Password)))
        {
            Status.Text = hasVault ? "パスワードを入力してください。" : "8文字以上の同じパスワードを2回入力してください。";
            return;
        }
        Password.Clear();
        PasswordAgain.Clear();
        unlocking = true;
        UnlockButton.IsEnabled = false;
        int generation = vaultGeneration;
        var opened = new Vault();
        try
        {
            await Task.Run(() => opened.Open(password));
            hasVault = true;
            passwordFailures = 0;
            if (generation != vaultGeneration || !Secure || Tabs.SelectedItem != SnippetTab || !IsVisible) return;
            vault.Dispose();
            vault = opened;
            vaultTimer.Start();
            Status.Text = "保管庫を解錠しました。60秒で施錠します。";
        }
        catch (CryptographicException)
        {
            if (++passwordFailures >= 5)
            {
                nextUnlock = DateTime.UtcNow.AddSeconds(30);
                passwordFailures = 0;
            }
            Status.Text = "パスワードを確認してください。保管庫を解錠できませんでした。";
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or JsonException)
        {
            Status.Text = "保管庫を開けませんでした。";
        }
        finally
        {
            if (vault != opened) opened.Dispose();
            unlocking = false;
            if (Secure) RefreshSnippetCategories();
        }
    }

    private void LockVault(object sender, RoutedEventArgs e) => CloseVault("保管庫を施錠しました。");

    private void CloseVault(string? message = null)
    {
        ++vaultGeneration;
        Password.Clear();
        PasswordAgain.Clear();
        if (vault.IsOpen)
        {
            vaultTimer.Stop();
            vault.Dispose();
            if (Secure) RefreshSnippetCategories();
            if (message is not null) Status.Text = message;
        }
    }

    private void ClearHistory(object sender, RoutedEventArgs e)
    {
        if (MessageBox.Show(this, "かな漢字変換の学習履歴を消去しますか？", "YY IME",
            MessageBoxButton.YesNo, MessageBoxImage.Question) != MessageBoxResult.Yes) return;
        try
        {
            Registry.CurrentUser.DeleteSubKeyTree(@"Software\YY IME\ConversionHistory", false);
            Status.Text = "変換学習を消去しました。";
        }
        catch (UnauthorizedAccessException) { Status.Text = "変換学習を消去できませんでした。"; }
    }

    private void ShowLicense(object sender, RoutedEventArgs e)
    {
        var text = new TextBox
        {
            Text = File.ReadAllText(LocalData.Asset("licenses.txt")),
            IsReadOnly = true,
            TextWrapping = TextWrapping.Wrap,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            VerticalContentAlignment = VerticalAlignment.Top,
            Margin = new Thickness(12)
        };
        new Window
        {
            Owner = this,
            Title = "YY IME のライセンス",
            Width = 620,
            Height = 450,
            WindowStartupLocation = WindowStartupLocation.CenterOwner,
            Content = text
        }.ShowDialog();
    }

    private void CopyText(string text)
    {
        if (string.IsNullOrWhiteSpace(text)) { Status.Text = "コピーする文字がありません。"; return; }
        try
        {
            Clipboard.SetText(text);
            Status.Text = "クリップボードにコピーしました。";
        }
        catch (COMException) { Status.Text = "クリップボードを使えませんでした。"; }
    }

    private async Task InsertText(string text, bool singleLine = false)
    {
        if (inserting) return;
        if (string.IsNullOrWhiteSpace(text)) { Status.Text = "挿入する文字がありません。"; return; }
        if (singleLine && text.Any(char.IsControl))
        {
            Status.Text = "挿入するコマンド行から改行や制御文字を除いてください。";
            return;
        }
        if (target is not { } destination)
        {
            Status.Text = "入力先で Ctrl+Alt+K を押してパネルを開いてください。";
            return;
        }
        inserting = true;
        try
        {
            bool restored = WindowsInput.Restore(destination);
            await Dispatcher.Yield(DispatcherPriority.Background);
            if (!IsVisible || !restored || !destination.SameFocus() || !WindowsInput.TypeText(text))
            {
                ShowPanel();
                Status.Text = "挿入先を確認できないか、入力が拒否されました。元の画面でパネルを開き直してください。";
                return;
            }
            target = null;
            HidePanel();
        }
        finally { inserting = false; }
    }
}
