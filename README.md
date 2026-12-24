# NoteXX

Windows 11 x64용 한국어 메모장입니다. Rust로 작성했고, Windows의 Win32와 Rich Edit를 사용합니다. 실행에는 `NoteXX.exe` 한 파일이면 됩니다.

## 바로 사용하기

1. [최신 릴리스](https://github.com/minjjKang/NoteXX/releases/latest)에서 x64 MSI를 받아 설치하고 시작 메뉴에서 NoteXX를 엽니다. 이전 버전이 실행 중이면 Ctrl+Q로 먼저 종료하세요.
2. 새 탭에 글을 쓰거나 창으로 파일을 끌어 놓습니다. `Ctrl+O`로 여러 파일을 한 번에 열 수 있습니다.
3. `Ctrl+2`로 원문과 Markdown 미리보기를 나란히 놓습니다. 가운데 선을 끌어 너비를 조절합니다. `Ctrl+1`은 편집, `Ctrl+3`은 미리보기입니다.
4. `Ctrl+S`로 저장합니다. 새 문서에서 서식 도구나 미리보기를 사용하면 기본 확장자로 `.md`를 제안합니다. 다른 이름으로 저장하려면 `Ctrl+Shift+S`를 누릅니다.

[NoteXX 사용법과 단축키](docs/NoteXX%20사용법.md)를 앱으로 열면 Markdown 예제도 볼 수 있습니다.

### 글꼴과 메뉴

- 오른쪽 위 톱니바퀴 또는 **Ctrl+, → 글꼴**에서 Windows에 설치된 글꼴, 스타일, 크기(8~72pt)를 고릅니다. 한글과 영문, 숫자를 미리 보면서 조절할 수 있습니다. **기본값 복원**은 Consolas 보통 13pt로 돌아갑니다.
- 편집기 글꼴은 열려 있는 모든 창과 탭, 새 문서에 바로 적용됩니다. 저장한 파일의 내용과 Markdown 미리보기 서식은 유지됩니다. 확대·축소는 글꼴 설정과 별개입니다.
- 본문이나 찾기·바꾸기 입력칸에서 마우스 오른쪽 버튼을 누르거나 `Shift+F10`을 누릅니다. 자주 사용하는 잘라내기, 복사, 붙여넣기, 삭제는 메뉴 맨 위에 있습니다. 탭을 오른쪽 클릭하면 저장, 새 창으로 이동, 탭 닫기 등을 선택할 수 있습니다.
- 메뉴에서 방향키로 이동하고 Enter로 선택하거나 Esc로 닫습니다. 긴 목록은 마우스 휠과 Page Up·Down 키로 넘길 수 있습니다. 글꼴 이름의 영문 첫 글자나 크기 숫자를 입력해도 됩니다. Windows에서 고대비나 화면 읽기 기능이 감지되면 시스템 메뉴를 사용합니다.

### 업데이트

설정의 **자동 업데이트**는 기본으로 켜져 있습니다. 시작 30초 후와 이후 24시간마다 Windows PowerShell로 GitHub의 최신 정식 릴리스를 확인합니다. **업데이트 확인** 버튼은 이 설정을 꺼도 작동합니다. 문서와 설정은 전송하지 않습니다.

새 버전은 MSI를 다운로드해 GitHub가 제공한 SHA-256과 대조합니다. 설치판이 빈 탭 하나로 알림 영역에 대기할 때는 자동으로 설치하고 다시 대기합니다. 다른 경우에는 설치 여부와 문서 저장을 묻습니다. 설치 위치는 `%LOCALAPPDATA%\Programs\NoteXX`입니다. 삭제하기 전에는 notepad 연결을 꺼 주세요.

### 창과 백그라운드 실행

- `Ctrl+T`는 새 탭, `Ctrl+Shift+N`은 새 창입니다. 탭을 끌어서 순서를 바꾸거나 `Ctrl+Tab`과 `Ctrl+Shift+Tab`으로 이동할 수 있습니다. 여러 탭이 열려 있을 때 `Ctrl+Shift+M`을 누르면 현재 탭이 실행 취소 기록과 함께 새 창으로 이동합니다.
- 기본 설정에서는 **마지막 창의 X**를 누르면 알림 영역에서 대기합니다. 다시 실행하거나 알림 영역의 NoteXX 아이콘을 클릭하면 작업하던 창이 열립니다. 창이 보이는 상태에서 다시 실행하면 새 탭을 엽니다.
- **저장하지 않은 내용은 메모리에만 남습니다.** 재부팅, 강제 종료 또는 전원 차단 전에 파일로 저장하세요. 로그인 시 자동 실행은 등록하지 않습니다.
- `Ctrl+W`는 현재 탭을 닫습니다. **파일 → 완전히 종료** 또는 `Ctrl+Q`로 모든 창과 백그라운드 프로세스를 종료할 수 있습니다. 변경한 내용이 있으면 저장 여부를 묻습니다.
- 설정에서 시스템 테마를 따르거나 밝게·어둡게를 고를 수 있고, 백그라운드 실행과 자동 줄 바꿈을 끌 수 있습니다. 글꼴, 테마, 배율, 창 크기 등은 `%LOCALAPPDATA%\NoteXX\settings.ini`에 저장됩니다.

### 선택 사항인 Win + R 연결

기본값은 **꺼짐**입니다. 실행 파일을 계속 사용할 폴더에 둔 뒤 **설정 → Win + R에서 notepad 연결**을 켜고 확인합니다. `Win+R`에서 `notepad`를 입력하면 NoteXX를 열도록 현재 사용자의 Windows 셸에 등록합니다. 다른 프로그램에서 셸을 통해 같은 이름을 실행할 때도 적용될 수 있습니다.

- [Windows App Paths](https://learn.microsoft.com/en-us/windows/win32/shell/app-registration#using-the-app-paths-subkey)의 `HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\notepad.exe`에서 기본값을 백업하고 실행 경로를 등록합니다. 기존 `Path` 값, 시스템 파일, 다른 사용자 설정 및 문서 확장자 연결은 그대로 둡니다.
- 같은 스위치를 끄면 이전 값을 복원합니다. 다른 앱이 연결을 변경한 경우 그 값을 덮어쓰지 않습니다. **실행 파일을 이동하거나 삭제하기 전에 연결을 먼저 끄세요.**
- 이전 버전(여백)의 실행 연결은 자동으로 변경되지 않습니다. NoteXX에서 스위치를 켜고 이전을 확인하면 원래 복원 정보도 함께 옮깁니다. 이후 스위치를 끄면 여백을 연결하기 전의 설정으로 돌아갑니다.
- 전체 경로로 지정한 Windows 메모장, 명령줄의 실행 파일 검색, 관리 정책이 적용된 환경에서는 다른 프로그램이 열릴 수 있습니다.

## 편집과 파일 호환성

- 원문을 그대로 편집하면서 제목, 인용, 목록, 체크리스트, 강조, 취소선, 코드, 링크 및 간단한 표를 미리 봅니다. 표는 탭 간격으로 정렬합니다. 링크는 서식으로, 이미지는 대체 텍스트로 표시합니다. 외부 파일이나 웹 콘텐츠를 가져오지 않으며 HTML을 실행하지 않습니다.
- `Ctrl+F`로 찾고 `Ctrl+H`로 바꿉니다. `F3`과 `Shift+F3`으로 결과를 순회합니다. `Ctrl`과 마우스 휠 또는 `Ctrl++`, `Ctrl+-`로 50~300%까지 확대·축소하고 `Ctrl+0`으로 초기화합니다.
- UTF-8, UTF-8 BOM, BOM이 있는 UTF-16 LE·BE, 한국어 CP949를 지원합니다. 줄 끝은 CRLF, LF, CR을 지원합니다. 혼합된 줄 끝은 줄 순서에 따라 유지합니다. 인코딩과 줄 끝은 상태 표시줄에서 바꿀 수 있습니다.
- 저장할 때 같은 폴더의 임시 파일에 먼저 쓰고 디스크에 반영한 뒤 원본을 교체합니다. 파일 크기나 수정 시각이 바뀌면 덮어쓰기 전에 확인합니다.
- 파일 한도는 64 MiB입니다. 미리보기는 UTF-16 코드 단위 2,097,152개까지 제공합니다. 1,048,576개를 넘는 문서는 상태 표시줄에서 화면상의 줄 번호와 UTF-16 길이를 사용합니다.

## 명령줄 사용

```powershell
.\NoteXX.exe
.\NoteXX.exe "회의 기록.md" "할 일.txt"
.\NoteXX.exe --new-window "생각.md"
.\NoteXX.exe --new-tab
.\NoteXX.exe -- "--new-tab"
```

`--` 뒤의 인수는 모두 파일 이름으로 해석합니다. 이미 실행 중이면 같은 Windows 세션의 프로세스에 요청을 전달합니다.

## 소스에서 빌드하기

Windows 11 x64에서 압축을 푼 프로젝트 폴더를 PowerShell로 엽니다. 처음 빌드할 때는 의존성을 받기 위해 인터넷 연결이 필요합니다.

Rust 개발 환경이 없는 경우 다음 명령으로 이 폴더 안에만 빌드 도구를 준비할 수 있습니다.

```powershell
.\build.ps1 -LocalRust -Check -Package
```

`-LocalRust`는 Rust 1.100.1 및 LLVM 도구를 Rust 공식 배포 서버에서 내려받아 SHA-256을 확인하고 `.tools`에 풉니다. 시스템 PATH를 영구 변경하지 않습니다. Windows용 Rust 및 링커가 이미 설치되어 있다면 다음과 같이 실행합니다. Rust 1.85 이상이 필요합니다.

```powershell
.\build.ps1 -Check -Package
```

`-Check`는 서식 검사, Clippy, 단위 테스트를 실행합니다. `-Package`는 실행 파일에 더해 배포용 ZIP과 소스 ZIP을 만듭니다. 결과는 `dist`에 있습니다. 기본 Cargo 빌드는 `cargo build --release --locked`입니다.

```powershell
cargo test --locked -- --include-ignored
```

MSI를 만들려면 WiX Toolset 3.14.1의 [바이너리](https://github.com/wixtoolset/wix3/releases/tag/wix3141rtm)를 `.tools\wix`에 풀고 릴리스 빌드 후 `.\scripts\installer.ps1`을 실행합니다. GitHub에는 `v1.2.0` 형식의 정식 릴리스에 `NoteXX-1.2.0-x64.msi` 형식의 파일을 첨부합니다. 버전은 Cargo.toml과 일치해야 합니다. [GitHub Releases API](https://docs.github.com/en/rest/releases/releases)의 digest가 없는 파일은 설치하지 않습니다.

위 선택 테스트에는 고유한 임시 App Paths 이름으로 Windows 셸의 실행 경로를 검사한 뒤 그 이름을 제거하는 과정이 포함됩니다. 실제 `notepad.exe` 연결은 건드리지 않습니다. 라이브러리 고지는 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt)에 있습니다.
