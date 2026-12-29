using System;
using System.IO;
using System.Net;
using System.Threading;
using System.Threading.Tasks;

namespace V8ToolUi;

/// <summary>Загрузка по HTTPS с проверкой каждой переадресации.</summary>
static class Http
{
    /// <summary>Токен GitLab уходит только на адрес `root`: при переадресации в хранилище файлов он не нужен.
    /// Без `to` проверяется только ответ сервера. `explain` переводит код ошибки на человеческий язык.</summary>
    public static async Task Get(Uri url, Uri root, string service, string? token, Func<HttpStatusCode, string?> explain,
        Stream? to, IProgress<int>? percent, CancellationToken stop)
    {
        bool AtRoot(Uri u) => u.Scheme == root.Scheme && u.Authority == root.Authority;
        for (var hop = 0; hop < 5; hop++)
        {
            var q = WebRequest.CreateHttp(url);
            q.AllowAutoRedirect = false;
            q.UserAgent = "v8tool-ui";
            q.Timeout = q.ReadWriteTimeout = 60_000;
            if (token != null && AtRoot(url)) q.Headers["PRIVATE-TOKEN"] = token;
            using var _ = stop.Register(q.Abort);
            try
            {
                using var a = (HttpWebResponse)await q.GetResponseAsync();
                if ((int)a.StatusCode is >= 300 and < 400)
                {
                    var next = new Uri(url, a.Headers["Location"]);
                    if (next.Scheme != "https" && !next.IsLoopback) throw new UserError($"{service} переадресовал на незащищённый адрес {next.Host}");
                    url = next;
                    continue;
                }
                if (to == null) { q.Abort(); return; }
                using var from = a.GetResponseStream();
                var buffer = new byte[1 << 16];
                long done = 0;
                for (int n; (n = await from.ReadAsync(buffer, 0, buffer.Length, stop)) > 0;)
                {
                    to.Write(buffer, 0, n);
                    done += n;
                    if (a.ContentLength > 0) percent?.Report((int)(done * 100 / a.ContentLength));
                }
                if (a.ContentLength > 0 && done != a.ContentLength) throw new UserError("Файл скачан не полностью, повторите");
                return;
            }
            catch (WebException e)
            {
                stop.ThrowIfCancellationRequested();
                if ((e.Response as HttpWebResponse)?.StatusCode is not { } code)
                    throw new UserError($"Нет связи с {url.Host}: {(e.InnerException ?? e).Message}");
                if (!AtRoot(url)) throw new UserError($"Хранилище файлов {service} ({url.Host}) ответило ошибкой {(int)code}");
                throw new UserError(explain(code) ?? $"{service} ответил ошибкой {(int)code}");
            }
        }
        throw new UserError($"{service} слишком много раз переадресовал запрос");
    }
}
