using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Net;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

namespace V8ToolUi;

/// <summary>Релизы проекта GitLab: архив с .cfe или .cf и сведениями о сборке от `v8tool build`.</summary>
public sealed class GitLab
{
    readonly Uri root;
    readonly string project, token;

    public GitLab(string url, string project, string token)
    {
        if (!Uri.TryCreate(url.TrimEnd('/') + "/", UriKind.Absolute, out root!) || !(root.Scheme == "https" || root.IsLoopback))
            throw new UserError("Адрес GitLab должен начинаться с https://");
        this.project = project.Trim('/');
        this.token = token;
    }

    public sealed class Link { public string name = ""; public string url = ""; }
    public sealed class Assets { public List<Link> links = new(); }
    public sealed class Release
    {
        public string tag_name = "", name = "", description = "";
        public Assets assets = new();
        public Link? Archive => assets.links.FirstOrDefault(l => l.name.EndsWith(".zip", StringComparison.OrdinalIgnoreCase));
        public override string ToString() => name == "" ? tag_name : name;
    }
    sealed class Manifest { public string? sha256 { get; set; } }

    public async Task<List<Release>> Releases(CancellationToken stop)
    {
        using var body = new MemoryStream();
        await Get(new Uri(root, $"api/v4/projects/{Uri.EscapeDataString(project)}/releases?per_page=20"), body, null, stop);
        var all = new JavaScriptSerializer { MaxJsonLength = int.MaxValue }
            .Deserialize<List<Release>>(System.Text.Encoding.UTF8.GetString(body.ToArray()));
        return all.Where(r => r.Archive != null).ToList();
    }

    /// <summary>Файл релиза GitLab отдаёт по другим правам, чем список: проверяет их, не скачивая архив.</summary>
    public Task CheckDownload(Release r, CancellationToken stop) => Get(ArchiveUrl(r), null, null, stop);

    /// <summary>Скачивает архив релиза и возвращает файлы конфигураций, сверенные с SHA-256 из сведений о сборке.</summary>
    public async Task<List<string>> Download(Release r, string dir, IProgress<int> percent, CancellationToken stop)
    {
        var url = ArchiveUrl(r);
        var zip = Path.Combine(dir, "release.zip");
        using (var f = File.Create(zip)) await Get(url, f, percent, stop);
        return await Task.Run(() => Unpack(zip, dir));
    }

    Uri ArchiveUrl(Release r)
    {
        var url = new Uri(r.Archive!.url);
        if (url.Scheme != root.Scheme || url.Authority != root.Authority)
            throw new UserError($"Архив релиза лежит не в GitLab, а на {url.Host}. Скачайте его сами и выберите файлы с диска.");
        return url;
    }

    /// <summary>Имена из архива в пути не попадают: они могут быть искажены или вести за пределы каталога.</summary>
    public static List<string> Unpack(string zip, string dir)
    {
        var files = new List<string>();
        var known = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        using var archive = ZipFile(zip);
        foreach (var e in archive.Entries)
        {
            var ext = Path.GetExtension(e.FullName).ToLowerInvariant();
            if (ext is ".cfe" or ".cf")
            {
                var to = Path.Combine(dir, $"file-{files.Count}{ext}");
                using (var from = e.Open())
                using (var f = File.Create(to)) from.CopyTo(f);
                files.Add(to);
            }
            else if (ext == ".json")
            {
                using var reader = new StreamReader(e.Open());
                var sha = new JavaScriptSerializer().Deserialize<Manifest>(reader.ReadToEnd())?.sha256;
                if (sha != null) known.Add(sha);
            }
        }
        if (files.Count == 0) throw new UserError("В архиве нет файлов .cfe или .cf");
        foreach (var f in files)
        {
            using var sha = SHA256.Create();
            using var s = File.OpenRead(f);
            var hash = BitConverter.ToString(sha.ComputeHash(s)).Replace("-", "");
            if (!known.Contains(hash)) throw new UserError("Файл в архиве не совпадает со сведениями о сборке (SHA-256). Релиз повреждён или собран не через v8tool build.");
        }
        return files;
    }

    static ZipArchive ZipFile(string path)
    {
        try { return new ZipArchive(File.OpenRead(path), ZipArchiveMode.Read); }
        catch (InvalidDataException) { throw new UserError("Архив релиза повреждён"); }
    }

    Task Get(Uri url, Stream? to, IProgress<int>? percent, CancellationToken stop) =>
        Http.Get(url, root, "GitLab", token, code => code switch
        {
            HttpStatusCode.Unauthorized => "GitLab не принял токен: он неверный, истёк или отозван",
            HttpStatusCode.Forbidden => "GitLab узнал токен, но не разрешил доступ (403). Нужны право read_api и роль в проекте не ниже Reporter: "
                + "с ролью Guest список релизов виден, а файлы не скачиваются.",
            HttpStatusCode.NotFound => "GitLab не нашёл проект или файл: проверьте путь проекта и доступ токена",
            _ => null,
        }, to, percent, stop);
}
