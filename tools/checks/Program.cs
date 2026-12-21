using System.Security.Cryptography;
using System.Text;
using YyIme;

static void Check(bool condition, string name)
{
    if (!condition) throw new InvalidOperationException(name);
}

var linux = new CommandCatalog(LocalData.Asset("commands/linux.txt"), true);
var powershell = new CommandCatalog(LocalData.Asset("commands/powershell.txt"), false);

static string Complete(CommandCatalog catalog, string query, string label)
{
    var item = catalog.Explain(query, query.Length).First(e => e.Label == label && e.Replacement is not null);
    return query[..item.Start] + item.Replacement + query[(item.Start + item.Length)..];
}

Check(Complete(linux, "sudo syst", "systemctl") == "sudo systemctl ", "Wrapper completion");
Check(Complete(linux, "LANG=C l", "ls") == "LANG=C ls ", "Environment assignment");
Check(Complete(linux, "ls ", "-a, --all") == "ls -a ", "Option spacing");
Check(Complete(linux, "ls", "-a, --all") == "ls -a ", "Option without trailing whitespace");
Check(Complete(linux, "ls -l", "-la") == "ls -la", "Bundled flags");
Check(Complete(linux, "cat a | so", "sort") == "cat a | sort ", "Pipeline completion");
Check(Complete(linux, "grep \"a|b\" --rec", "--recursive") == "grep \"a|b\" --recursive ", "Quoted pipeline");
Check(Complete(linux, "ls --sort=t", "time") == "ls --sort=time ", "Equals value");
Check(Complete(linux, "find . -type ", "f") == "find . -type f ", "Enumerated value");
Check(Complete(linux, "sudo tar ", "tar -xzvf archive.tar.gz") == "sudo tar -xzvf archive.tar.gz", "Example replacement");
Check(linux.Explain("git -C dir commit -", 19).Any(e => e.Label.StartsWith("--amend")), "Nested command");
Check(linux.Explain("tar -czvf ", 10).Any(e => e.Label == "<ファイル>"), "Bundled option value");
Check(Complete(powershell, "Get-Process | get-ch", "Get-ChildItem") == "Get-Process | Get-ChildItem ", "PowerShell case");
Check(Complete(powershell, "PS C:\\> gci -rec", "-Recurse") == "PS C:\\> gci -Recurse ", "PowerShell prompt and alias");
Check(Complete(powershell, "Set-ExecutionPolicy -Scope cur", "CurrentUser") ==
    "Set-ExecutionPolicy -Scope CurrentUser ", "PowerShell parameter value");
Check(LocalData.Words("written")[0].Label == "write", "English inflection");
Check(LocalData.Words("look up")[0].Label == "lookup", "English multiword term");
Check(LocalData.Phrases().Count == 249, "Android phrase catalog");

var name = Path.Combine(Path.GetTempPath(), $"yy-ime-test-{Guid.NewGuid():N}.vault");
try
{
    using var vault = new Vault(name);
    var item = new Snippet("Sample title", "Sample group", "Sample body 非公開");
    vault.Open("long example password");
    vault.Save(new() { item });
    var encrypted = File.ReadAllBytes(name);
    Check(!Encoding.UTF8.GetString(encrypted).Contains(item.Title), "Encrypted title");
    Check(!Encoding.UTF8.GetString(encrypted).Contains(item.Text), "Encrypted body");
    vault.Dispose();
    try
    {
        vault.Open("wrong password");
        throw new InvalidOperationException("Wrong password succeeded");
    }
    catch (CryptographicException) { }
    vault.Open("long example password");
    Check(vault.Items.Single() == item, "Vault roundtrip");
    vault.Dispose();
    encrypted[^1] ^= 1;
    File.WriteAllBytes(name, encrypted);
    try
    {
        vault.Open("long example password");
        throw new InvalidOperationException("Damaged vault opened");
    }
    catch (CryptographicException) { }
}
finally { File.Delete(name); }
Console.WriteLine("Desktop checks passed.");
