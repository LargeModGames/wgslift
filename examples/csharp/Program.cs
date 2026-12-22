// Translates an HLSL file while the program runs, and prints the bindings and the constant
// buffers, or the errors: dotnet run -- <file.hlsl> [entry point]
using System.Diagnostics;
using System.Text.Json;
using System.Text.Json.Serialization;

if (args.Length == 0)
{
    Console.Error.WriteLine("usage: layout <file.hlsl> [entry point]");
    return 2;
}

var json = new JsonSerializerOptions(JsonSerializerDefaults.Web);
var folder = Directory.CreateTempSubdirectory("wgslift");
try
{
    var wgsl = Path.Combine(folder.FullName, "shader.wgsl");
    var start = new ProcessStartInfo("wgslift") { RedirectStandardOutput = true, RedirectStandardError = true };
    foreach (var argument in new[] { "-o", wgsl, "--reflect", "-", "--diagnostics", "json", args[0] })
        start.ArgumentList.Add(argument);
    if (args.Length > 1)
    {
        start.ArgumentList.Add("--entry");
        start.ArgumentList.Add(args[1]);
    }

    using var process = Process.Start(start)!;
    var errors = process.StandardError.ReadToEndAsync();
    var output = process.StandardOutput.ReadToEnd();
    process.WaitForExit();
    foreach (var line in errors.Result.Split('\n', StringSplitOptions.RemoveEmptyEntries))
    {
        var message = JsonSerializer.Deserialize<Message>(line, json)!;
        Console.Error.WriteLine($"{message.File}({message.Line},{message.Column}): {message.Severity}: {message.Text}");
    }
    if (process.ExitCode != 0)
        return process.ExitCode;

    var reflection = JsonSerializer.Deserialize<Reflection>(output, json)!;
    if (reflection.Version != 1)
        throw new NotSupportedException($"version {reflection.Version} of the reflection");
    Console.WriteLine($"{reflection.Stage} shader {reflection.EntryPoint}, {new FileInfo(wgsl).Length} bytes of WGSL");
    foreach (var binding in reflection.Bindings)
    {
        Console.WriteLine($"@group({binding.Group}) @binding({binding.Number}) {binding.Name}: {binding.Kind.Type}");
        foreach (var member in binding.Kind.Members ?? [])
            Console.WriteLine($"    {member.Offset,4} {member.Name} ({member.Layout.Size} bytes)");
    }
    return 0;
}
finally
{
    folder.Delete(recursive: true);
}

record Message(string Severity, [property: JsonPropertyName("message")] string Text, string? File, int? Line, int? Column);

record Reflection(int Version, string Stage, string EntryPoint, Binding[] Bindings);

record Binding(string Name, int Group, [property: JsonPropertyName("binding")] int Number, Kind Kind);

// The other fields depend on `Type`.
record Kind(string Type, Member[]? Members);

record Member(string Name, int Offset, Layout Layout);

record Layout(int Size);
