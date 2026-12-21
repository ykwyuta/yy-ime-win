using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text.Json;

namespace YyIme;

internal sealed record Phrase(string Category, string Japanese, string English);
internal sealed record Snippet(string Title, string Category, string Text)
{
    public override string ToString() => Title;
}
internal static class LocalData
{
    private static readonly string Folder = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "YY IME");
    public static string Asset(string name) => Path.Combine(AppContext.BaseDirectory, "assets", name);
    public static T Load<T>(string file, T fallback) =>
        File.Exists(Path.Combine(Folder, file))
            ? JsonSerializer.Deserialize<T>(File.ReadAllBytes(Path.Combine(Folder, file))) ?? fallback : fallback;
    public static void Save<T>(string file, T data) => Write(file, JsonSerializer.SerializeToUtf8Bytes(data));

    private static void Write(string file, byte[] bytes) => WriteFile(FilePath(file), bytes);

    public static void WriteFile(string path, byte[] bytes)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        var tmp = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            using (var stream = new FileStream(tmp, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                stream.Write(bytes);
                stream.Flush(flushToDisk: true);
            }
            File.Move(tmp, path, overwrite: true);
        }
        finally { if (File.Exists(tmp)) File.Delete(tmp); }
    }

    public static List<Phrase> Phrases()
    {
        var data = new List<Phrase>();
        var category = "";
        foreach (var line in File.ReadLines(Asset("phrases.txt")))
        {
            if (line.StartsWith("@ ")) category = line[2..];
            else if (!line.StartsWith('#') && line.Split(" | ", 2) is [var ja, var en])
                data.Add(new(category, ja.Replace(@"\n", "\n"), en.Replace(@"\n", "\n")));
        }
        return data;
    }

    public static List<Entry> Words(string query)
    {
        var term = query.Trim().Trim('.', ',', '?', '!', '"', '\'');
        return File.ReadLines(Asset("words.tsv"))
            .Where(line => line.Length > 0 && !line.StartsWith('#'))
            .Select(line => line.Split('\t'))
            .Where(parts => parts.Length == 4 && (parts[0].StartsWith(term, StringComparison.OrdinalIgnoreCase) ||
                parts[1].Split(',').Any(alias => alias.Equals(term, StringComparison.OrdinalIgnoreCase))))
            .OrderByDescending(p => p[0].Equals(term, StringComparison.OrdinalIgnoreCase) ||
                p[1].Split(',').Any(alias => alias.Equals(term, StringComparison.OrdinalIgnoreCase)))
            .Select(p => new Entry(p[0], $"{p[2]}\n\n{p[3]}"))
            .ToList();
    }

    public static string FilePath(string name) => Path.Combine(Folder, name);
}

internal sealed class Vault : IDisposable
{
    private static readonly string DefaultPath = LocalData.FilePath("vault.dat");
    private static byte[] Magic => "YYV1"u8.ToArray();
    private const int SaltSize = 16, NonceSize = 12, TagSize = 16;
    private byte[]? key;
    private byte[]? salt;
    private readonly string path;
    public List<Snippet> Items { get; private set; } = new();

    public Vault(string? path = null) => this.path = path ?? DefaultPath;
    public static bool Exists => File.Exists(DefaultPath);

    public void Open(string password)
    {
        Dispose();
        var file = File.Exists(path) ? File.ReadAllBytes(path) : null;
        if (file is not null && (file.Length < 4 + SaltSize + NonceSize + TagSize ||
            !file.AsSpan(0, 4).SequenceEqual(Magic))) throw new InvalidDataException("保管庫の形式が違います。");
        var activeSalt = file is null ? RandomNumberGenerator.GetBytes(SaltSize) : file.AsSpan(4, SaltSize).ToArray();
        var activeKey = Rfc2898DeriveBytes.Pbkdf2(password, activeSalt, 600_000, HashAlgorithmName.SHA256, 32);
        try
        {
            if (file is not null)
            {
                const int nonceOffset = 4 + SaltSize;
                const int tagOffset = nonceOffset + NonceSize;
                const int dataOffset = tagOffset + TagSize;
                var plain = new byte[file.Length - dataOffset];
                using var aes = CreateAes(activeKey);
                try
                {
                    aes.Decrypt(file.AsSpan(nonceOffset, NonceSize), file.AsSpan(dataOffset),
                        file.AsSpan(tagOffset, TagSize), plain, Magic);
                    Items = JsonSerializer.Deserialize<List<Snippet>>(plain) ?? new();
                }
                finally { CryptographicOperations.ZeroMemory(plain); }
            }
            salt = activeSalt;
            key = activeKey;
            if (file is null) Save(Items);
        }
        catch
        {
            CryptographicOperations.ZeroMemory(activeKey);
            Dispose();
            throw;
        }
    }

    public void Save(List<Snippet> items)
    {
        if (key is null || salt is null) throw new InvalidOperationException("保管庫は施錠中です。");
        var nonce = RandomNumberGenerator.GetBytes(NonceSize);
        var plain = JsonSerializer.SerializeToUtf8Bytes(items);
        var output = new byte[4 + SaltSize + NonceSize + TagSize + plain.Length];
        Magic.CopyTo(output, 0);
        salt.CopyTo(output, 4);
        nonce.CopyTo(output, 4 + SaltSize);
        using var aes = CreateAes(key);
        try
        {
            aes.Encrypt(nonce, plain, output.AsSpan(4 + SaltSize + NonceSize + TagSize),
                output.AsSpan(4 + SaltSize + NonceSize, TagSize), Magic);
            LocalData.WriteFile(path, output);
            Items = items;
        }
        finally { CryptographicOperations.ZeroMemory(plain); }
    }

    private static AesGcm CreateAes(byte[] key) =>
#if NET8_0_OR_GREATER
        new(key, TagSize);
#else
        new(key);
#endif

    public void Dispose()
    {
        if (key is not null) CryptographicOperations.ZeroMemory(key);
        key = null;
        salt = null;
        Items = new();
    }

    public bool IsOpen => key is not null;
}
