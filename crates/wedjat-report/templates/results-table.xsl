<?xml version="1.0" encoding="UTF-8"?>
<!-- Wedjat example stylesheet: an HTML table of the found files. -->
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html"/>
  <xsl:template match="/">
    <html>
      <head><title>Found files</title></head>
      <body>
        <table border="1">
          <tr><th>Path</th><th>Size</th><th>Modified</th><th>Hits</th></tr>
          <xsl:apply-templates select="wedjat-results/file"/>
        </table>
      </body>
    </html>
  </xsl:template>
  <xsl:template match="file">
    <tr>
      <td><xsl:value-of select="@path"/></td>
      <td><xsl:value-of select="@size"/></td>
      <td><xsl:value-of select="@modified"/></td>
      <td><xsl:value-of select="@hits"/></td>
    </tr>
  </xsl:template>
</xsl:stylesheet>
