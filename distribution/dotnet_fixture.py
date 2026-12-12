"""Common settings and assembly locations for .NET fixtures."""

import shutil
import subprocess
import xml.etree.ElementTree as ET

TARGET_FRAMEWORK = "net10.0"


def release_assembly(project, *, rid=None):
    output = project.parent / "bin" / "Release" / TARGET_FRAMEWORK
    if rid is not None:
        output /= rid
    return output / (project.stem + ".dll")


def run_fixture(dotnet, assembly, *, cwd, env, libraries=(), arguments=()):
    for library in libraries:
        shutil.copyfile(library, assembly.parent / library.name)
    subprocess.run([dotnet, assembly, *arguments], cwd=cwd, env=env, check=True)


def console_project(*, references=None, **properties):
    project = ET.Element("Project", Sdk="Microsoft.NET.Sdk")
    group = ET.SubElement(project, "PropertyGroup")
    for name, value in {
        "OutputType": "Exe",
        "TargetFramework": TARGET_FRAMEWORK,
        "AnalysisLevel": "10.0-recommended",
        "UseAppHost": "false",
        "ImplicitUsings": "enable",
        "Nullable": "enable",
        "TreatWarningsAsErrors": "true",
        **properties,
    }.items():
        ET.SubElement(group, name).text = value
    if references is not None:
        group = ET.SubElement(project, "ItemGroup")
        for assembly in references:
            reference = ET.SubElement(group, "Reference", Include=assembly.stem)
            ET.SubElement(reference, "HintPath").text = str(assembly)
    return project
