# SPDX-License-Identifier: AGPL-3.0-only
$ErrorActionPreference = 'Stop'
$fx = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
$bin = Join-Path $PSScriptRoot '..\MiaoStep-Panel.exe'
$refs = @('System.dll','System.Core.dll','System.Xml.dll','System.Xaml.dll','System.Web.Extensions.dll','WPF\WindowsBase.dll','WPF\PresentationCore.dll','WPF\PresentationFramework.dll') | ForEach-Object { '/reference:' + (Join-Path $fx $_) }
& (Join-Path $fx 'csc.exe') /nologo /target:winexe /optimize+ /platform:x64 /codepage:65001 /warnaserror+ "/out:$bin" "/win32icon:$PSScriptRoot\..\cat.ico" "/resource:$PSScriptRoot\Panel.xaml,Panel.xaml" @refs "$PSScriptRoot\Panel.cs"
if ($LASTEXITCODE -ne 0) { throw 'Panel compilation failed.' }
Write-Output $bin
