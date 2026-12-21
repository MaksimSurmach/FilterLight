using System;
using FilterLight.Host.Tray;
using Xunit;

namespace FilterLight.Tests.Tray;

public sealed class SignInTests
{
    [Fact]
    public void RegistrationIsExplicitQuotedRepairableAndRemovable()
    {
        string? value = null;
        var app = new SignIn(@"C:\Test App\FilterLight.exe", () => value, next => value = next);
        Assert.Equal(Registration.Missing, app.Inspect());
        Assert.True(app.Change(Registration.Missing, true));
        Assert.Equal("\"C:\\Test App\\FilterLight.exe\" --tray", value);
        var moved = new SignIn(@"D:\New\FilterLight.exe", () => value, next => value = next);
        Assert.Equal(Registration.Moved, moved.Inspect());
        Assert.True(moved.Change(Registration.Moved, true));
        Assert.True(moved.Change(Registration.Current, false));
        Assert.Null(value);
    }

    [Fact]
    public void ChangedOrDeniedEntryCannotReportSuccess()
    {
        string? value = null;
        var app = new SignIn(@"C:\Test\FilterLight.exe", () => value, _ => throw new UnauthorizedAccessException());
        Assert.Throws<UnauthorizedAccessException>(() => app.Change(Registration.Missing, true));
        value = "another command";
        Assert.False(app.Change(Registration.Missing, true));
        Assert.False(app.Change(Registration.Conflict, false));
    }
}
