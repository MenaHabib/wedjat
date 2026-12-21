<?xml version="1.0" encoding="UTF-8"?>
<!-- Wedjat example stylesheet: a Markdown list of found files with their matching lines.
     Export the "lines" report to include the lines. -->
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="text"/>
  <xsl:template match="/">
    <xsl:text># Search results&#10;&#10;</xsl:text>
    <xsl:for-each select="wedjat-results/file">
      <xsl:text>- **</xsl:text>
      <xsl:value-of select="@path"/>
      <xsl:text>** (</xsl:text>
      <xsl:value-of select="@hits"/>
      <xsl:text> hits)&#10;</xsl:text>
      <xsl:for-each select="line">
        <xsl:text>  - line </xsl:text>
        <xsl:value-of select="@number"/>
        <xsl:text>: `</xsl:text>
        <xsl:value-of select="."/>
        <xsl:text>`&#10;</xsl:text>
      </xsl:for-each>
    </xsl:for-each>
  </xsl:template>
</xsl:stylesheet>
