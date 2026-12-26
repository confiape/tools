# Firma e instalador de Windows

Consultado el 2026-12-26. Precios sin impuestos, salvo donde se dice. **La compra y el informe a Microsoft los decide una persona: aquí
está la propuesta, no una decisión tomada.**

## El problema

Defender marcó dos compilaciones del instalador (`Trojan:Win32/Bearfoos.A!ml` y `B!ml`) y dejó pasar otras. El programa suelto sale limpio.
El sufijo `!ml` es de sus modelos de aprendizaje automático: no reconoce un virus concreto, calcula un parecido. Por eso cambia entre compilaciones, y
una revisión limpia no garantiza la siguiente.

## Propuesta

1. **Informar el falso positivo**, gratis, con los pasos de abajo. Corrige ese archivo; no promete nada para los siguientes.
2. **Firmar el programa, el desinstalador y el instalador** en cada versión, siempre con la misma identidad. Qué comprar depende de dos datos:
   - Persona en Estados Unidos o Canadá: **Azure Artifact Signing**, unos 9,99 USD al mes.
   - En otro país, si el proyecto se publica con una licencia de código abierto y no se vende: **Certum Open Source en la nube**, 49 EUR.
   - En otro país y sin esa licencia: **SSL.com IV**, 129 USD al año más su firma en la nube (180 USD al año).
3. **Hasta entonces, repartir el ZIP portátil.** No se pide a nadie que apague Defender ni que añada una exclusión.

## Qué cambia al firmar

- **Defender:** ayuda, pero no garantiza nada. Microsoft dice que usa la reputación del certificado para calcular la del archivo, y que firmar es
  [una de las formas más eficaces de reducir las detecciones por error](https://www.microsoft.com/en-us/security/blog/2018/08/16/partnering-with-the-industry-to-minimize-false-positives/).
  También que [no hay una lista de programas permitidos](https://learn.microsoft.com/en-us/defender-xdr/developer-faq) en la que pedir entrar. Un
  certificado nuevo empieza sin reputación, y si un archivo firmado con él se marca, perjudica a los demás.
- **SmartScreen** es otro sistema. Con firma muestra el nombre de quien publica, pero
  [sigue avisando hasta reunir descargas](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation): semanas y cientos de
  instalaciones. Sin firma, cada versión empieza de cero; con la misma firma, la reputación puede pasar a la siguiente.
- **Los certificados EV ya no se saltan ese aviso.** No compensa pagar más por uno.
- **Privacidad:** el certificado de una persona lleva su nombre legal, y cualquiera lo ve en el archivo. El de Microsoft añade ciudad, provincia y país.

## Opciones

| Opción | Precio | Quién puede | Identidad |
|---|---|---|---|
| [Azure Artifact Signing](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart) (antes Trusted Signing) | [unos 9,99 USD al mes](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options) | Personas: solo Estados Unidos y Canadá. Empresas: también la UE, Reino Unido y otros | Documento oficial, dirección y cara. Suscripción de Azure de pago |
| [Certum Open Source en la nube](https://shop.certum.eu/open-source-code-signing-on-simplysign.html) | 49 EUR | [Solo personas](https://support.certum.eu/en/code-signing-required-documents/), con un proyecto público de código abierto. Si se vende el programa, lo revocan. No publica límite de países | Documento oficial y una factura de luz, agua o teléfono |
| [SSL.com IV](https://www.ssl.com/products/software-integrity/code-signing/iv/) | 129 USD al año, más [eSigner](https://www.ssl.com/guide/esigner-pricing-for-code-signing/) (20 USD al mes o 180 al año) o una llave de 379 USD | Personas, sin empresa. Países: sin confirmar | Documento oficial |
| [Certificado OV](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options) de otra entidad | 150 a 300 USD al año | Empresas, en cualquier país | Datos legales de la empresa |
| [SignPath Foundation](https://signpath.org/terms) | Gratis | Proyectos de código abierto con reputación. **Hoy este no cumple** | No pide la de la persona. Publica «SignPath Foundation» |
| [Microsoft Store con MSIX](https://learn.microsoft.com/en-us/windows/apps/publish/partner-center/open-a-developer-account) | Gratis, con la firma de Microsoft | Personas y empresas | Documento oficial y selfi |

- **El repositorio no tiene licencia**, así que hoy no es código abierto aunque sea público, y no puede pedir ni Certum Open Source ni SignPath.
  Ponerle una es otra decisión. Slint se usa ahora con su licencia gratuita, que no es de código abierto, pero
  [también se ofrece con GPLv3](https://github.com/slint-ui/slint/blob/master/LICENSE.md).
- **SignPath** exige además que no haya componentes propietarios, versiones ya publicadas, una política de firma en la página y reputación comprobable. El
  proyecto es nuevo y no tiene versiones publicadas. Se puede volver a mirar más adelante.
- **La Store** es lo único que evita del todo SmartScreen, y Microsoft la llama la mejor forma de evitar errores de Defender. Pide hacer un paquete
  MSIX, donde el inicio con el sistema y otras partes funcionan de otra manera, y pasar su revisión. Descargar videos de otros sitios puede chocar con
  [su norma sobre servicios de terceros](https://learn.microsoft.com/en-us/windows/apps/publish/store-policies). Subir allí el instalador actual no ahorra el certificado.
- **Firmar uno mismo** (certificado autofirmado) no sirve para repartir: Windows lo trata igual que sin firma.

## El instalador

- **NSIS se queda.** Ya instalaba solo para el usuario, sin administrador, en una carpeta normal y con desinstalador. Faltaba decir quién publica: ahora
  el programa y el instalador llevan empresa, copyright y nombre original, y «Aplicaciones instaladas» muestra el editor, la página y dónde pedir ayuda.
  Es información para las personas: no se espera que cambie lo que decide Defender. Al firmar, el editor debe ser el nombre del certificado.
- **MSI** es estándar y útil para empresas, pero tampoco lleva firma por sí mismo. Descartado mientras nadie lo pida: habría que mantener otro instalador.
- **MSIX** fuera de la Store no se instala sin una firma de confianza, así que no evita la compra.
- **Descartado: ofuscar, empaquetar, cifrar, rellenar o probar cambios hasta que Defender calle.** Es lo que hace un virus, y la siguiente compilación volvería a fallar.
- **Descartado: una revisión con Defender en cada cambio del CI.** Los equipos de GitHub son Windows Server. Una revisión limpia allí no prueba
  Windows 11 y daría una confianza falsa. Lo que se midió está en el pull request del issue #1.

## Informar el falso positivo

Se manda **el instalador exacto que Defender marcó**: otra compilación es otro archivo. Si ya no está, hay que esperar a la próxima detección y guardar los datos de antes.

1. En el Windows 11 donde ocurrió, abre **Seguridad de Windows → Protección antivirus y contra amenazas → Historial de protección** y copia el nombre completo de
   la detección. En PowerShell, `Get-MpThreatDetection` da la fecha y el archivo, y `(Get-MpComputerStatus).AntivirusSignatureVersion` la versión de las firmas.
2. Anota la huella del instalador en el equipo donde se compiló: `sha256sum tools-slint_0.1.0_x64-setup.exe`.
3. Abre <https://www.microsoft.com/en-us/wdsi/filesubmission>, elige **Software developer**, pulsa **Continue** e inicia sesión con una cuenta de Microsoft. Hazlo desde
   el equipo donde se compiló, para no tener que sacar el archivo de la cuarentena.
4. Rellena:
   - *Security product*: **Microsoft Defender Antivirus (Windows 11)**.
   - *Company name*, si lo pide: `confiape`.
   - *Priority*, si la pide: **Medium**. *High* es solo para emergencias.
   - *Select the file*: el `…_x64-setup.exe` marcado (máximo 50 MB). No el ZIP ni el programa, que salen limpios.
   - *What do you believe this file is?*: **Incorrectly detected as malware/malicious**.
   - *Detection name*: el nombre copiado, por ejemplo `Trojan:Win32/Bearfoos.B!ml`.
   - *Definition version*: la versión de las firmas.
   - *Additional information*: el texto de abajo, con los datos entre corchetes cambiados.
5. Revisa y envía. Microsoft guarda el archivo. El resultado sale en <https://www.microsoft.com/wdsi/submissionhistory>.
6. Cuando digan que está corregido, actualiza Defender y prueba **ese mismo archivo** en Windows 11. Si no aceptan el error, la página del resultado
   tiene un formulario de contacto para desarrolladores.

```text
I am the developer of Tools Slint, a free offline toolbox for developers written in Rust.
Source code: https://github.com/confiape/tools

The attached file is our own installer. Microsoft Defender Antivirus on Windows 11 blocks it when it runs.
Detection: [Trojan:Win32/Bearfoos.B!ml]
Security intelligence version: [1.xxx.xxx.x]
SHA-256: [hash]
Date: [yyyy-mm-dd]

We believe this is a false positive of machine learning. The detection comes and goes between builds of the same
source, and the program inside the installer is reported as clean when it is scanned on its own.

The installer is a standard NSIS 3 installer, built with packaging/installer.nsi in the repository. It needs no
administrator rights. It copies the program, its licenses and an uninstaller to %LOCALAPPDATA%\Programs\Tools Slint,
creates one Start menu shortcut and one entry in "Installed apps", and can open the program at the end. It downloads
nothing, bundles no other software, and is not obfuscated. It is not digitally signed yet.

Please review the file and correct the detection. Thank you.
```

## Sin confirmar

- Si firmar habría evitado estas dos detecciones: Microsoft no lo promete.
- El precio de Azure en su propia página, que no lo muestra sin abrirla en un navegador: el dato es de la documentación de Microsoft.
- Cuánto dura el certificado de Certum: la página del producto no lo dice. Tampoco si acepta todos los países.
- En qué países acepta SSL.com a personas.
- Si Microsoft Store aceptaría la descarga de videos.
- La página de envío se leyó sin iniciar sesión: los campos pueden cambiar un poco al entrar.
