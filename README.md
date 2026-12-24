# NoteXX

Windows 11 x64용 한국어 메모장입니다. Rust로 작성했고, Windows의 Win32와 Rich Edit를 사용합니다. 실행에는 `NoteXX.exe` 한 파일이면 됩니다.

## 바로 사용하기

1. [최신 릴리스](https://github.com/minjjKang/NoteXX/releases/latest)에서 정식 서명된 x64 MSIX를 받아 설치하고 시작 메뉴에서 NoteXX를 엽니다. 이전 버전이 실행 중이면 Ctrl+Q로 먼저 종료하세요.
2. 새 탭에 글을 쓰거나 창으로 파일을 끌어 놓습니다. `Ctrl+O`로 여러 파일을 한 번에 열 수 있습니다.
3. `Ctrl+Shift+P`로 원문과 Markdown 미리보기를 나란히 놓습니다. 가운데 선을 끌어 너비를 조절합니다. `Ctrl+Shift+E`로 편집 화면으로 돌아가고 `Ctrl+P`로 미리보기를 켜거나 끕니다.
4. `Ctrl+S`로 저장합니다. 새 문서에서 서식 도구나 미리보기를 사용하면 기본 확장자로 `.md`를 제안합니다. 다른 이름으로 저장하려면 `Ctrl+Shift+S`를 누릅니다.

[NoteXX 사용법과 단축키](docs/NoteXX%20사용법.md)를 앱으로 열면 Markdown 예제도 볼 수 있습니다.

### 글꼴과 메뉴

- 설정은 창마다 별도 탭으로 열리고 **Ctrl+W**로 닫습니다. 오른쪽 위 톱니바퀴 또는 **Ctrl+, → 글꼴**에서 Windows에 설치된 글꼴, 스타일, 크기(8~72pt)를 고릅니다. 한글과 영문, 숫자를 미리 보면서 조절할 수 있습니다. **기본값 복원**은 Consolas 보통 13pt로 돌아갑니다.
- 편집기 글꼴은 열려 있는 모든 창과 탭, 새 문서에 바로 적용됩니다. 저장한 파일의 내용과 Markdown 미리보기 서식은 유지됩니다. 확대·축소는 글꼴 설정과 별개입니다.
- 본문이나 찾기·바꾸기 입력칸에서 마우스 오른쪽 버튼을 누르거나 `Shift+F10`을 누릅니다. 자주 사용하는 잘라내기, 복사, 붙여넣기, 삭제는 메뉴 맨 위에 있습니다. 탭을 오른쪽 클릭하면 저장, 새 창으로 이동, 탭 닫기 등을 선택할 수 있습니다.
- 메뉴에서 방향키로 이동하고 Enter로 선택하거나 Esc로 닫습니다. 긴 목록은 마우스 휠과 Page Up·Down 키로 넘길 수 있습니다. 글꼴 이름의 영문 첫 글자나 크기 숫자를 입력해도 됩니다. Windows에서 고대비나 화면 읽기 기능이 감지되면 시스템 메뉴를 사용합니다.

### 업데이트

설정의 **자동 업데이트**는 기본으로 켜져 있습니다. 시작 30초 후와 이후 24시간마다 Windows PowerShell로 GitHub의 최신 정식 릴리스를 확인합니다. **업데이트 확인** 버튼은 이 설정을 꺼도 작동합니다. 문서와 설정은 전송하지 않습니다.

새 버전은 MSIX를 다운로드해 GitHub가 제공한 SHA-256과 대조합니다. 설치판이 빈 탭 하나로 알림 영역에 대기할 때는 자동으로 설치하고 다시 대기합니다. 다른 경우에는 설치 여부와 문서 저장을 묻습니다. 설치 전 패키지 이름, 게시자, 버전, 아키텍처와 Windows 서명을 확인합니다.

### 창과 백그라운드 실행

- `Ctrl+1`~`Ctrl+9`는 해당 번호의 탭으로 이동합니다. `Ctrl+T`는 새 탭, `Ctrl+Shift+N`은 새 창입니다. 탭을 끌어서 순서를 바꾸거나 `Ctrl+Tab`과 `Ctrl+Shift+Tab`으로 이동할 수 있습니다. 여러 탭이 열려 있을 때 `Ctrl+Shift+M`을 누르면 현재 탭이 실행 취소 기록과 함께 새 창으로 이동합니다.
- 기본 설정에서는 **마지막 창의 X**를 누르면 알림 영역에서 대기합니다. 다시 실행하거나 알림 영역의 NoteXX 아이콘을 클릭하면 작업하던 창이 열립니다. 창이 보이는 상태에서 다시 실행하면 새 탭을 엽니다.
- **저장하지 않은 내용은 메모리에만 남습니다.** 재부팅, 강제 종료 또는 전원 차단 전에 파일로 저장하세요. 로그인 시 자동 실행은 등록하지 않습니다.
- `Ctrl+W`는 현재 탭을 닫습니다. **파일 → 완전히 종료** 또는 `Ctrl+Q`로 모든 창과 백그라운드 프로세스를 종료할 수 있습니다. 변경한 내용이 있으면 저장 여부를 묻습니다.
- 설정에서 시스템 테마를 따르거나 밝게·어둡게를 고를 수 있고, 백그라운드 실행과 자동 줄 바꿈을 끌 수 있습니다. 글꼴, 테마, 배율, 창 크기 등은 `%LOCALAPPDATA%\NoteXX\settings.ini`에 저장됩니다.

## MSIX 설치와 이전

1. 기존 MSI나 포터블 버전에서 **Win + R에서 notepad 연결**을 켰다면 먼저 끕니다. 작성 중인 문서를 저장하고 **Ctrl+Q**로 완전히 종료합니다.
2. 기존 MSI 설치판은 Windows 설정의 **설치된 앱**에서 제거합니다. MSI와 MSIX는 서로 다른 설치 방식이므로 최초 한 번 직접 전환합니다. 설정과 붙여넣은 이미지는 `%LOCALAPPDATA%\NoteXX`에 있습니다. 다른 PC로 옮길 때는 이 폴더도 백업하세요.
3. 정식 서명된 `.msix` 파일을 열어 설치합니다. 파일명이 `-test.msix`로 끝나면 아래 테스트 인증서 절차를 먼저 따릅니다.
4. NoteXX **설정 → Windows 앱 실행 별칭** 또는 Windows **설정 → 앱 → 고급 앱 설정 → 앱 실행 별칭**에서 `notexx.exe`를 확인합니다. Win+R에서 `notexx`를 실행하세요. `notepad`도 사용하려면 해당 별칭에서 NoteXX를 선택하고, 충돌하면 기존 메모장의 같은 별칭을 끕니다. 시스템 경로나 정책에 따라 Windows 메모장이 먼저 실행될 수 있습니다.

### 로컬 테스트 서명

직접 만든 테스트 빌드에만 사용하세요. 함께 받은 공개 인증서의 SHA-256을 빌드한 사람이 제공한 값과 대조해야 합니다. 인증서 신뢰는 PC 전체에 적용됩니다. 신뢰할 수 있는 파일에 한해 관리자 PowerShell에서 아래 명령을 실행합니다.

```powershell
Get-FileHash .\NoteXX-1.3.0-x64-test.cer -Algorithm SHA256
Import-Certificate -FilePath .\NoteXX-1.3.0-x64-test.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople
```

테스트를 마치면 테스트 앱을 제거하고 `certlm.msc`에서 **신뢰할 수 있는 사람 → 인증서**를 열어 해당 지문과 일치하는 인증서만 제거합니다. 정식 인증서의 발급 대상이 바뀌면 패키지 ID도 달라지므로 테스트 앱을 제거한 후 정식판을 설치합니다. [Microsoft 서명 가이드](https://learn.microsoft.com/en-us/windows/msix/package/sign-msix-package-guide)

## 편집과 파일 호환성

- 원문을 그대로 편집하면서 제목, 인용, 목록, 체크리스트, 강조, 취소선, 코드, 링크 및 간단한 표를 미리 봅니다. 표는 탭 간격으로 정렬합니다. 링크는 서식으로 표시합니다. 외부 이미지는 대체 텍스트로 표시하며 HTML을 실행하지 않습니다.
- **Ctrl+Shift+L**로 Markdown 편집 미리 보기를 엽니다. 기호를 남겨 둔 채 제목과 강조 등의 스타일을 적용합니다. 분할 보기나 미리 보기에서 체크박스를 클릭하면 원문의 `[ ]`와 `[x]`가 바뀝니다.
- 스크린샷 등 비트맵을 **Ctrl+V**로 붙여넣으면 PNG가 `%LOCALAPPDATA%\NoteXX\Images`에 저장되고 분할 보기가 열립니다. 문서에는 NoteXX 전용 `notexx-image:` 링크가 들어갑니다. 다른 기기에서는 이미지 폴더도 같은 위치로 복사하세요. 링크를 지워도 원본 이미지는 남습니다. 큰 이미지와 미리보기 용량 한도를 넘는 이미지는 대체 텍스트로 표시됩니다.
- `Ctrl+F`로 본문 위에 찾기 창을 띄우고 `Ctrl+H`로 바꾸기를 엽니다. Esc로 닫습니다. 미리보기에서는 표시된 텍스트를 검색합니다. `F3`과 `Shift+F3`으로 결과를 순회합니다. `Ctrl`과 마우스 휠 또는 `Ctrl++`, `Ctrl+-`로 50~300%까지 확대·축소하고 `Ctrl+0`으로 초기화합니다.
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

`-Check`는 서식 검사, Clippy, 단위 테스트를 실행합니다. `-Package`는 실행 파일에 더해 서명 전 MSIX, 포터블 ZIP과 소스 ZIP을 만듭니다. 결과는 `dist`에 있습니다. 기본 Cargo 빌드는 `cargo build --release --locked`입니다.

```powershell
cargo test --locked -- --include-ignored
```

Windows SDK 빌드 도구는 첫 패키징 때 NuGet에서 내려받아 SHA-256을 검증합니다. 로컬 테스트 빌드는 PowerShell 7에서 `.\build.ps1 -LocalRust -Check -TestSign`으로 만듭니다. 테스트 개인 키는 사용자별 DPAPI로 보호해 `.tools\signing`에 보관합니다. 이 폴더는 배포하지 마세요.

정식 빌드는 코드 서명 인증서를 현재 사용자 개인 저장소에 준비한 뒤 `.\build.ps1 -LocalRust -Check -Thumbprint <인증서_지문>`으로 만듭니다. 패키지 이름과 인증서의 Subject를 계속 유지하세요. GitHub 정식 릴리스에는 Cargo.toml 버전과 같은 태그(예: `v1.3.0`)와 `NoteXX-1.3.0-x64.msix` 형식의 파일을 사용합니다. 테스트 인증서와 테스트 패키지는 정식 채널에 배포하지 마세요. [GitHub Releases API](https://docs.github.com/en/rest/releases/releases)의 digest가 없는 파일은 설치하지 않습니다.

위 선택 테스트에는 고유한 임시 App Paths 이름으로 Windows 셸의 실행 경로를 검사한 뒤 그 이름을 제거하는 과정이 포함됩니다. 실제 `notepad.exe` 연결은 건드리지 않습니다. 라이브러리 고지는 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt)에 있습니다.
